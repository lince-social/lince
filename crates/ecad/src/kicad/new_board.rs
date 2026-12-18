//! **Add board from sheet** (Ailuros 11): the project's sheet becomes a new `.kicad_pcb` with the
//! stack, outline and footprints the builder selected, every pad carrying the net the sheet gives
//! its pin.
//!
//! **The sheet is the authority.** Each part is one occurrence of [`ProjectSheet::parts`], placed
//! once whatever number of units it is drawn in, with the `(path ...)` KiCad cross-probes through,
//! so a pad answers to its sheet pin ([`crate::kicad::board::BoardFile::cross_probe`]). A pad's net
//! is the sheet net of the pin of its number, named as [`ProjectSheet::project`] names it. A
//! footprint other than the one the symbol names may be selected, and it is refused unless every
//! pin of the symbol still lands on a pad of it and every pad on a pin ([`local_part`]).
//!
//! **Copied, not redrawn.** A library footprint is copied whole: its pads, its graphics (the
//! fabrication outline, the courtyard reserved in 09) and its hidden properties. Only its name, its
//! reference and value, its identity and each pad's net and identity are the board's own.
//!
//! **Laid out to be moved.** The parts start in one row across the middle of the outline, front
//! side, unturned, in reference order, 5 mm apart; a row that does not fit the outline is refused
//! with the part that overflowed. Nothing is routed: a new board is the circuit's copper still to
//! be laid.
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
use crate::kicad::circuit::ProjectSheet;
use crate::kicad::component::{local_footprint, local_part};
use crate::kicad::footprint::Pad;
use crate::kicad::layout;
use crate::kicad::sexpr::{Atom, Node, write};
use crate::kicad::{BOARD_VERSION, GENERATOR, Identities, mm_to_nm, nm_to_mm};
use crate::{MAX_COORD, Point, Result};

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

    /// KiCad's layer table: the copper of this stack and the technical layers a footprint uses,
    /// by KiCad 10's own numbers.
    fn layers(self) -> String {
        let copper = match self {
            Self::Two => r#"(0 "F.Cu" signal) (2 "B.Cu" signal)"#,
            Self::Four => {
                r#"(0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)"#
            }
        };
        format!(
            "  (layers\n    {copper}\n    (1 \"F.Mask\" user) (3 \"B.Mask\" user) (13 \"F.Paste\" user) \
             (15 \"B.Paste\" user)\n    (5 \"F.SilkS\" user) (7 \"B.SilkS\" user) (25 \"Edge.Cuts\" \
             user)\n    (31 \"F.CrtYd\" user) (29 \"B.CrtYd\" user) (35 \"F.Fab\" user) (33 \"B.Fab\" \
             user))\n"
        )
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

/// A new board, not yet written to the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewBoard {
    /// Its file in the KiCad project: the root sheet's stem with `.kicad_pcb`, so KiCad opens it
    /// with the project.
    pub file: String,
    pub text: String,
    /// One line per placed part: reference, footprint, anchor and its pads' nets.
    pub placed: Vec<String>,
}

/// The sheet of `files` (the KiCad project's own files, by name) as a new board, following
/// `plan`. Refused when the project already has that board, when a part cannot be placed by its
/// footprint, or when the parts do not fit the outline. The text is read back by the board codec
/// and the layout reader before it is returned.
pub fn add_board_from_sheet(
    files: &BTreeMap<String, Vec<u8>>,
    plan: &BoardPlan,
    ids: &mut Identities,
) -> Result<NewBoard> {
    let sheet = ProjectSheet::read(files)?;
    let stem = sheet
        .root()
        .strip_suffix(".kicad_sch")
        .ok_or("the root sheet is not a .kicad_sch")?
        .to_owned();
    let file = format!("{stem}.kicad_pcb");
    if files.contains_key(&file) {
        return Err(format!(
            "the project already has {file}; a board is added once and then edited"
        ));
    }
    let parts = sheet.parts()?;
    if let Some(unknown) = plan
        .footprints
        .keys()
        .find(|r| !parts.iter().any(|p| &p.reference == *r))
    {
        return Err(format!("the sheet has no part {unknown} to give a footprint"));
    }
    // The net of every sheet terminal, named as the projection names it.
    let projection = sheet.project(files, 1)?;
    // Every symbol pin of a terminal takes its net, so a pad landed through a stacked pin
    // carries the net of the function it joins.
    let mut net_of = BTreeMap::new();
    for net in projection.document.design().nets.values() {
        for pin in &net.pins {
            net_of.insert(*pin, net.name.clone());
        }
    }
    let nets: BTreeMap<_, String> = projection
        .pins
        .iter()
        .filter_map(|(sheet_pin, pin)| Some((sheet_pin.clone(), net_of.get(pin)?.clone())))
        .collect();

    let [width, height] = plan.outline;
    let mut text = format!(
        "(kicad_pcb (version {BOARD_VERSION}) (generator \"{GENERATOR}\")\n  (general (thickness \
         1.6)) (paper \"A4\")\n{}  (setup (pad_to_mask_clearance 0))\n  (gr_rect (start 0 0) (end \
         {} {}) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \
         \"{}\"))\n",
        plan.stack.layers(),
        nm_to_mm(width),
        nm_to_mm(height),
        ids.next()
    );
    let mut placed = Vec::new();
    let mut cursor = ROW_GAP;
    for part in &parts {
        let footprint = plan
            .footprints
            .get(&part.reference)
            .unwrap_or(&part.footprint);
        // Every pin lands on a pad of the chosen footprint and every pad on a pin.
        local_part(files, &part.symbol, footprint)
            .map_err(|why| format!("{} cannot take {footprint}: {why}", part.reference))?;
        let (from, library) = local_footprint(files, footprint)
            .map_err(|why| format!("{}: {why}", part.reference))?;
        let pads = &library.footprint().pads;
        let [lo, hi] = extent(pads).ok_or_else(|| format!("{from} has no pads"))?;
        let at = [cursor - lo[0], height / 2 - (lo[1] + hi[1]) / 2];
        if at[0] + hi[0] > width - ROW_GAP || at[1] + lo[1] < 0 || at[1] + hi[1] > height {
            return Err(format!(
                "{} does not fit the {} × {} mm outline after the parts before it; widen the \
                 outline",
                part.reference,
                nm_to_mm(width),
                nm_to_mm(height)
            ));
        }
        cursor = at[0] + hi[0] + ROW_GAP;
        let mut pad_nets = Vec::new();
        let mut items = vec![
            Node::Atom(Atom::symbol("footprint")),
            Node::Atom(Atom::string(footprint.clone())),
            Node::list("layer", vec![Node::Atom(Atom::string("F.Cu"))]),
            Node::list("uuid", vec![Node::Atom(Atom::string(ids.next()))]),
            Node::list(
                "at",
                vec![
                    Node::Atom(Atom::number(nm_to_mm(at[0]))),
                    Node::Atom(Atom::number(nm_to_mm(at[1]))),
                ],
            ),
        ];
        for (key, value, layer) in [
            ("Reference", part.reference.as_str(), "F.SilkS"),
            ("Value", footprint_name(footprint), "F.Fab"),
        ] {
            items.push(Node::list(
                "property",
                vec![
                    Node::Atom(Atom::string(key)),
                    Node::Atom(Atom::string(value)),
                    Node::list(
                        "at",
                        vec![
                            Node::Atom(Atom::number("0")),
                            Node::Atom(Atom::number("0")),
                            Node::Atom(Atom::number("0")),
                        ],
                    ),
                    Node::list("layer", vec![Node::Atom(Atom::string(layer))]),
                ],
            ));
        }
        items.push(Node::list(
            "path",
            vec![Node::Atom(Atom::string(part.path.clone()))],
        ));
        let library_root = library.source().root();
        for item in library_root.items().iter().skip(2) {
            match item.head() {
                Some("version" | "generator" | "generator_version" | "uuid" | "layer" | "at") => {}
                Some("property") if matches!(item.text(1), Some("Reference" | "Value")) => {}
                Some("pad") => {
                    let number = item.text(1).unwrap_or_default().to_owned();
                    let Node::List(fields) = item else { continue };
                    let mut fields: Vec<Node> = fields
                        .iter()
                        .filter(|f| !matches!(f.head(), Some("uuid" | "net")))
                        .cloned()
                        .collect();
                    if let Some(name) = part.pins.get(&number).and_then(|pin| nets.get(pin)) {
                        fields.push(Node::list("net", vec![Node::Atom(Atom::string(name))]));
                        pad_nets.push(format!("{number} {name}"));
                    }
                    fields.push(Node::list("uuid", vec![Node::Atom(Atom::string(ids.next()))]));
                    items.push(Node::List(fields));
                }
                _ => items.push(item.clone()),
            }
        }
        text.push_str("  ");
        text.push_str(&write(&Node::List(items)));
        text.push('\n');
        placed.push(format!(
            "{} {footprint} at ({}, {}) mm: {}",
            part.reference,
            nm_to_mm(at[0]),
            nm_to_mm(at[1]),
            pad_nets.join(", ")
        ));
    }
    text.push_str(")\n");

    // Read back by the board codec and the layout reader every later edit goes through.
    let board = BoardFile::parse(&file, text.as_bytes())?;
    layout::design(&board)?;
    Ok(NewBoard { file, text, placed })
}

/// The lands' bounding box in footprint coordinates, `[min, max]`.
fn extent(pads: &[Pad]) -> Option<[Point; 2]> {
    let mut out: Option<[Point; 2]> = None;
    for pad in pads {
        let reach = pad.size[0].max(pad.size[1]) / 2;
        let [lo, hi] = [
            [pad.at[0] - reach, pad.at[1] - reach],
            [pad.at[0] + reach, pad.at[1] + reach],
        ];
        if lo.iter().chain(&hi).any(|v| v.abs() > MAX_COORD / 4) {
            return None;
        }
        out = Some(match out {
            None => [lo, hi],
            Some([a, b]) => [
                [a[0].min(lo[0]), a[1].min(lo[1])],
                [b[0].max(hi[0]), b[1].max(hi[1])],
            ],
        });
    }
    out
}

/// `Name` of `Nickname:Name`.
fn footprint_name(lib_id: &str) -> &str {
    lib_id.split_once(':').map_or(lib_id, |(_, name)| name)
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
/// stands outside the outline or the width is out of range.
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
            let outline = layout::design(board)?.design.board;
            let r = VIA[0] / 2;
            if at[0] - r < outline.min[0]
                || at[1] - r < outline.min[1]
                || at[0] + r > outline.max[0]
                || at[1] + r > outline.max[1]
            {
                return Err(format!(
                    "a via at ({}, {}) mm stands outside the board outline",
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
