//! The lossless editing policy: write only supported changes, explain every
//! read-only boundary, and reopen staged bytes before committing.
//!
//! [`file_support`] presents the operations one file admits, together with every
//! construct this codec does not interpret and the span where it sits.
//! [`supported`] answers the same question for one target: if an unknown
//! construct could change the meaning of the requested edit, the file is
//! preserved and the boundary is explained instead. [`apply`] stages new bytes
//! for every affected file, reopens and re-parses them, compares terminals,
//! bindings, layers, coordinates, orientations and rules against the intent, and
//! refuses the whole edit on any mismatch. [`three_way`] reviews a file another
//! program changed against the base it was imported from.
//!
//! Flipping a placement between the faces is one of the changes this codec writes.
//! KiCad stores a back-side footprint with the mirror already applied, so the flip is a
//! transform of the stored bytes and never a guess: see [`flip`]. One rule carries it —
//! every local y changes sign, every local angle is negated and every `F.*` layer becomes its
//! `B.*` partner — and it reaches the pads, the properties, the silkscreen, courtyard and
//! fabrication graphics, the vertices of a polygon, the primitives of a custom pad and the
//! corner names of a chamfer. Flipping twice returns the original bytes exactly, which is why a
//! field that opens its own line is refused rather than reflowed, and why every way of adding
//! the back-side `(justify mirror)` marker is reversed by the way of removing it.
use crate::kicad::board::BoardFile;
use crate::kicad::footprint::{FootprintFile, Pad, pad_node};
use crate::kicad::library_table::{LibraryEntry, LibraryTable, MAX_ENTRIES, TableKind};
use crate::kicad::sexpr::{Atom, Node, Rewrite, Source, Span, write};
use crate::kicad::sheet::{
    LabelKind, PlacedSymbol, SheetFile, junction_node, label_node, quarter_turn, symbol_node,
    wire_node,
};
use crate::kicad::symbol::{SymbolDraft, SymbolLibrary, copied_definition, definition_node};
use crate::kicad::{Identities, Side, deg_to_mdeg, is_uuid, mdeg_to_deg, mm_to_nm, nm_to_mm};
use crate::{Point, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Maximum edits in one staged change set.
pub const MAX_EDITS: usize = 4096;

/// What an edit addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A placed schematic symbol, by UUID.
    Symbol {
        /// Symbol instance UUID.
        uuid: String,
    },
    /// One property of a placed symbol.
    SymbolProperty {
        /// Symbol instance UUID.
        uuid: String,
        /// Property key, for example `Value`.
        key: String,
    },
    /// A schematic wire, by UUID.
    Wire {
        /// Wire UUID.
        uuid: String,
    },
    /// A schematic junction, by UUID.
    Junction {
        /// Junction UUID.
        uuid: String,
    },
    /// A schematic label of any kind, by UUID.
    Label {
        /// Label UUID.
        uuid: String,
    },
    /// A board footprint placement, by UUID.
    Placement {
        /// Placement UUID.
        uuid: String,
    },
    /// A board track segment, by UUID.
    Segment {
        /// Segment UUID.
        uuid: String,
    },
    /// A board via, by UUID.
    Via {
        /// Via UUID.
        uuid: String,
    },
    /// A board graphic at the file root (`gr_line`, `gr_rect`, `gr_poly`, ...), by UUID.
    Graphic {
        /// Graphic UUID.
        uuid: String,
    },
    /// A board zone, a copper pour or a keepout, by UUID.
    Zone {
        /// Zone UUID.
        uuid: String,
    },
    /// One pad of a placement.
    Pad {
        /// Placement UUID.
        footprint: String,
        /// Pad number.
        pad: String,
    },
    /// The file itself, for additions.
    Root,
}
impl Target {
    /// A short description for a finding.
    pub fn describe(&self) -> String {
        match self {
            Self::Symbol { uuid } => format!("symbol {uuid}"),
            Self::SymbolProperty { uuid, key } => format!("symbol {uuid} property {key:?}"),
            Self::Wire { uuid } => format!("wire {uuid}"),
            Self::Junction { uuid } => format!("junction {uuid}"),
            Self::Label { uuid } => format!("label {uuid}"),
            Self::Placement { uuid } => format!("placement {uuid}"),
            Self::Segment { uuid } => format!("segment {uuid}"),
            Self::Via { uuid } => format!("via {uuid}"),
            Self::Graphic { uuid } => format!("board graphic {uuid}"),
            Self::Zone { uuid } => format!("zone {uuid}"),
            Self::Pad { footprint, pad } => format!("placement {footprint} pad {pad}"),
            Self::Root => "the file root".to_string(),
        }
    }
    fn uuid(&self) -> Option<&str> {
        match self {
            Self::Symbol { uuid }
            | Self::SymbolProperty { uuid, .. }
            | Self::Wire { uuid }
            | Self::Junction { uuid }
            | Self::Label { uuid }
            | Self::Placement { uuid }
            | Self::Segment { uuid }
            | Self::Via { uuid }
            | Self::Zone { uuid }
            | Self::Graphic { uuid } => Some(uuid),
            Self::Pad { footprint, .. } => Some(footprint),
            Self::Root => None,
        }
    }
}

/// A closed shape [`Change::AddEdgeCut`] draws on `Edge.Cuts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EdgeShape {
    /// An axis-aligned rectangle by two opposite corners.
    Rect {
        /// One corner.
        start: Point,
        /// The opposite corner.
        end: Point,
    },
    /// A circle by its centre and radius.
    Circle {
        /// Centre.
        center: Point,
        /// Radius, nm.
        radius: i64,
    },
    /// A closed polygon of 3 to [`crate::MAX_OUTLINE`] corners, in drawing order.
    Poly(Vec<Point>),
}

/// The `Edge.Cuts` graphic [`Change::AddEdgeCut`] appends, or why `shape` draws no closed
/// contour on the board.
fn edge_cut_node(shape: &EdgeShape, uuid: &str) -> Result<Node> {
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    let xy = |head: &str, p: Point| Node::list(head, vec![num(p[0]), num(p[1])]);
    let (head, corners, mut items) = match shape {
        EdgeShape::Rect { start, end } => {
            if start[0] == end[0] || start[1] == end[1] {
                return Err("an outline rectangle has a width and a height".to_owned());
            }
            (
                "gr_rect",
                vec![*start, *end],
                vec![xy("start", *start), xy("end", *end)],
            )
        }
        EdgeShape::Circle { center, radius } => {
            let edge = [center[0].saturating_add(*radius), center[1]];
            if *radius <= 0 {
                return Err("an outline circle has a positive radius".to_owned());
            }
            (
                "gr_circle",
                vec![
                    *center,
                    edge,
                    [center[0].saturating_sub(*radius), center[1].saturating_sub(*radius)],
                ],
                vec![xy("center", *center), xy("end", edge)],
            )
        }
        EdgeShape::Poly(points) => {
            if !(3..=crate::MAX_OUTLINE).contains(&points.len()) {
                return Err(format!(
                    "an outline polygon has 3 to {} corners, not {}",
                    crate::MAX_OUTLINE,
                    points.len()
                ));
            }
            let n = points.len();
            let twice: i128 = (0..n)
                .map(|k| {
                    let ([x0, y0], [x1, y1]) = (points[k], points[(k + 1) % n]);
                    i128::from(x0) * i128::from(y1) - i128::from(x1) * i128::from(y0)
                })
                .sum();
            if twice == 0 {
                return Err("an outline polygon encloses no area".to_owned());
            }
            (
                "gr_poly",
                points.clone(),
                vec![Node::list(
                    "pts",
                    points.iter().map(|p| xy("xy", *p)).collect(),
                )],
            )
        }
    };
    if let Some(p) = corners.iter().find(|p| !crate::valid_point(**p)) {
        return Err(format!(
            "({}, {}) mm is outside the board frame",
            nm_to_mm(p[0]),
            nm_to_mm(p[1])
        ));
    }
    items.push(Node::list(
        "stroke",
        vec![
            Node::list("width", vec![num(50_000)]),
            Node::list("type", vec![Node::Atom(Atom::symbol("default"))]),
        ],
    ));
    items.push(Node::list("fill", vec![Node::Atom(Atom::symbol("no"))]));
    items.push(Node::list(
        "layer",
        vec![Node::Atom(Atom::string("Edge.Cuts"))],
    ));
    items.push(Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]));
    Ok(Node::list(head, items))
}

/// A change this codec knows how to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// One member of a guarded, connectivity-checked sheet hierarchy edit.
    Hierarchy(crate::kicad::hierarchy::Page),
    /// Place a new symbol on a sheet, and `uuid` must be fresh. A `lib_id` the sheet's
    /// `lib_symbols` lacks is copied there from the project symbol library its nickname
    /// names in `sym-lib-table`, as KiCad does on placement; the instance carries the
    /// definition's `Footprint` as a hidden property.
    AddSymbol {
        /// `Nickname:Name` of the library symbol.
        lib_id: String,
        /// The explicitly selected package. Without one, use the embedded definition.
        footprint: Option<String>,
        /// Reference designator.
        reference: String,
        /// Value text.
        value: String,
        /// Anchor in sheet nanometres.
        at: Point,
        /// Rotation in millidegrees. Quarter turns only.
        rotation_mdeg: i32,
        /// Which unit of a multi-unit symbol.
        unit: u8,
        /// Fresh identity.
        uuid: String,
    },
    /// Retain the instance UUID, pin UUIDs, wires, value, annotation and
    /// drawing pose. A reviewed order code and independently versioned part
    /// record travel on this occurrence, never on all uses of a symbol.
    Substitute {
        expected: String,
        lib_id:String,
        footprint:String,
        record:String,
        order:String,
    },
    /// Remove a placed symbol, which is what undoing an accepted proposal needs.
    RemoveSymbol,
    /// Add a label of any of the three kinds.
    AddLabel {
        /// Local, global or hierarchical.
        kind: LabelKind,
        /// Label text. A global label joins every other one with this text.
        text: String,
        /// Anchor in sheet nanometres.
        at: Point,
        /// Rotation in millidegrees. Quarter turns only.
        rotation_mdeg: i32,
        /// Fresh identity.
        uuid: String,
    },
    /// Remove a label.
    RemoveLabel,
    /// Set a symbol property value.
    SetProperty {
        /// New value.
        value: String,
    },
    /// Move a placed symbol on the sheet.
    MovePlacement {
        /// New anchor in sheet nanometres.
        to: Point,
        /// New rotation in millidegrees; the sheet format allows quarter turns.
        rotation_mdeg: i32,
    },
    /// Add a wire.
    AddWire {
        /// First endpoint.
        from: Point,
        /// Second endpoint.
        to: Point,
        /// Fresh identity.
        uuid: String,
    },
    /// Remove a wire.
    RemoveWire,
    /// Add a junction dot.
    AddJunction {
        /// Position.
        at: Point,
        /// Fresh identity.
        uuid: String,
    },
    /// Remove a junction dot.
    RemoveJunction,
    /// Rename a label. The terminals keep their identities.
    RenameLabel {
        /// New text.
        text: String,
    },
    /// Rename the reference designator of the placed symbol at [`Target::Symbol`]: its
    /// `Reference` property and the `(reference ...)` of every path in its `(instances ...)`,
    /// with any legacy root `(symbol_instances ...)` path that ends at it, so no copy of the old
    /// name is left behind. Its identity, pins and nets are kept. Refused when the name is
    /// blank, already its own, or carried by another symbol that is not a further unit of it.
    RenameReference {
        /// The new reference designator.
        reference: String,
    },
    /// Add a footprint placement to a board.
    AddFootprint {
        /// `Nickname:Name`.
        lib_id: String,
        /// Fresh identity.
        uuid: String,
        /// Anchor in board nanometres.
        at: Point,
        /// Rotation in millidegrees; any angle is allowed.
        rotation_mdeg: i32,
        /// Which side.
        side: Side,
        /// Schematic symbol instance path this placement answers to.
        path: Option<String>,
        /// Reference designator.
        reference: String,
        /// Value text.
        value: String,
        /// Pads, already expressed in the side's frame.
        pads: Vec<Pad>,
    },
    /// Place a copy of a library footprint on a board, addressed at the board root: every item
    /// the `.kicad_mod` holds comes with it — pads, courtyard, fab and silk outlines, hidden
    /// properties, attributes and the 3D model — where [`Change::AddFootprint`] writes pads alone.
    /// The copy takes `lib_id`, `uuid`, the pose, `path`, the `Reference` and `Value` texts and a
    /// net on each pad `nets` names. Every identity nested inside it is minted afresh from `uuid`
    /// ([`Identities::seeded`]), so two placements of one footprint never share one, and the same
    /// change always plans the same bytes. A back-side copy is mirrored by the same flip
    /// [`Change::MoveFootprint`] uses, so a construct the flip cannot carry refuses by name.
    PlaceLibraryFootprint {
        /// The library footprint: the complete `.kicad_mod` text as the library stores it.
        text: String,
        /// `Nickname:Name`.
        lib_id: String,
        /// Fresh identity.
        uuid: String,
        /// Anchor in board nanometres.
        at: Point,
        /// Rotation in millidegrees on the board; any angle is allowed.
        rotation_mdeg: i32,
        /// Which side.
        side: Side,
        /// Schematic symbol instance path this placement answers to.
        path: Option<String>,
        /// Reference designator.
        reference: String,
        /// Value text.
        value: String,
        /// Net name per pad number. A pad not named here is written without a net.
        nets: BTreeMap<String, String>,
    },
    /// Refit an approved, land-compatible package at the existing pose.
    /// Keep the board's actual pad and placement identities and every net.
    Refit { expected:String, lib_id:String, text:String },
    /// Move a footprint placement, and flip it when `side` is not the side it is on.
    MoveFootprint {
        /// New anchor in board nanometres.
        to: Point,
        /// The placement angle to write, in millidegrees. A flip about the board plane
        /// negates the angle, because mirroring the pad frame and turning it commute only
        /// that way (`M·R(a) = R(-a)·M`); [`Change::flip`] builds that pure flip.
        rotation_mdeg: i32,
        /// The side the placement ends on. Naming the side it is already on moves it without
        /// flipping it, which is what it has always meant.
        side: Side,
    },
    /// Add a track segment.
    AddSegment {
        /// Start point.
        start: Point,
        /// End point.
        end: Point,
        /// Width in nanometres.
        width: i64,
        /// Layer name.
        layer: String,
        /// Net name.
        net: Option<String>,
        /// Fresh identity.
        uuid: String,
    },
    /// Remove a track segment.
    RemoveSegment,
    /// Move both ends of a track segment, keeping its identity, width, layer and net: what a
    /// track start does when the part it leaves from moves.
    MoveSegment {
        /// New start point.
        start: Point,
        /// New end point.
        end: Point,
    },
    /// Add a via.
    AddVia {
        /// Centre.
        at: Point,
        /// Annular diameter in nanometres.
        size: i64,
        /// Hole diameter in nanometres.
        drill: i64,
        /// The two layers it spans.
        layers: (String, String),
        /// Net name.
        net: Option<String>,
        /// Fresh identity.
        uuid: String,
    },
    /// Remove a via.
    RemoveVia,
    /// Move a via to `to`, keeping its identity, size, drill, span and net: what dragging a
    /// route or the via itself does.
    MoveVia {
        /// New centre.
        to: Point,
    },
    /// Lock or unlock a track, a via or a zone ([`Target::Segment`], [`Target::Via`],
    /// [`Target::Zone`]): `(locked yes)` as KiCad 10 writes it, or no lock at all.
    SetLocked {
        /// Whether it ends locked.
        locked: bool,
    },
    /// Draw a copper pour or a keepout ([`crate::kicad::pour::ZoneDraft`]) at the board root;
    /// `uuid` must be fresh.
    AddZone {
        /// What to draw, with a pour's fill.
        zone: crate::kicad::pour::ZoneDraft,
        /// Fresh identity.
        uuid: String,
    },
    /// Remove one zone addressed by [`Target::Zone`].
    RemoveZone,
    /// Replace the fill of the pour at [`Target::Zone`] with `fills`, each polygon on one of its
    /// layers: what refilling it writes. A keepout is refused.
    SetZoneFill {
        /// The new fill.
        fills: Vec<(String, Vec<Point>)>,
    },
    /// Draw one closed shape on `Edge.Cuts` at the board root: the board's outline, or a cutout
    /// inside it ([`crate::kicad::frame`] tells the two apart by containment). `uuid` must be
    /// fresh. The stroke is KiCad's default 0.05 mm.
    AddEdgeCut {
        /// The shape.
        shape: EdgeShape,
        /// Fresh identity.
        uuid: String,
    },
    /// Remove one board graphic addressed by [`Target::Graphic`]; anything else is refused.
    RemoveGraphic,
    /// Remove one footprint placement addressed by [`Target::Placement`], with everything it
    /// carries. Tracks and vias that reached its pads stay where they are.
    RemoveFootprint,
    /// Set the net written on a pad ([`Target::Pad`]), or on a track or a via ([`Target::Segment`],
    /// [`Target::Via`]) when a net is renamed with its copper. Anything else is refused.
    SetPadNet {
        /// Net name.
        net: String,
    },
    /// Author a new symbol in a project symbol library, addressed at the file root. A library
    /// the change set names but the project does not carry yet is created empty first, so the
    /// first component of a project that has no circuit still lands in `Ailuros.kicad_sym`.
    AddLibrarySymbol {
        /// What to draw: name, pins, body and properties.
        draft: SymbolDraft,
        /// Fresh identity.
        uuid: String,
    },
    /// Author a new footprint as its own `.kicad_mod`, addressed at the file root. The file must
    /// not exist yet: an existing footprint keeps its identity, and writing over it would not.
    AddLibraryFootprint {
        /// The complete `.kicad_mod` text. Its footprint name is the file's stem.
        text: String,
    },
    /// Register the `Ailuros` nickname in a project library table, addressed at the file root.
    /// A table the project does not carry yet is created holding that nickname alone; one that
    /// already resolves the nickname elsewhere is refused rather than redirected.
    RegisterLibrary {
        /// Which of the two tables.
        kind: TableKind,
    },
    /// Keep a copy of another library's symbol in a project symbol library, addressed at the file
    /// root: a part kept from a parts library lands where a sheet places it from. The copy is
    /// renamed with its units, loses the identity of its source and names `footprint`
    /// ([`crate::kicad::symbol::copied_definition`]). A library that already holds `name` refuses.
    CopyLibrarySymbol {
        /// The `(symbol ...)` text, as [`crate::kicad::symbol::definition_text`] reads it.
        definition: String,
        /// The name it takes in the project library.
        name: String,
        /// `Nickname:Name` of the footprint it names.
        footprint: String,
    },
    /// Replace the kept copy `name` in a project symbol library with a newer release of it,
    /// addressed at the file root: an accepted update of a kept part. Refused unless the library
    /// still holds exactly `expected` (the copy as it was kept, written by [`crate::kicad::sexpr::write`]), so
    /// a symbol changed in the library since is never written over.
    ReplaceLibrarySymbol {
        /// The `(symbol ...)` the library holds now, as written text.
        expected: String,
        /// The newer `(symbol ...)` text, as [`crate::kicad::symbol::definition_text`] reads it.
        definition: String,
        /// The name the copy keeps.
        name: String,
        /// `Nickname:Name` of the footprint it names.
        footprint: String,
    },
    /// Replace a project library footprint with a newer release of it, addressed at the root of
    /// its `.kicad_mod`: an accepted update of a kept part whose footprint bytes changed. Refused
    /// unless the file still holds exactly `expected`; the new text keeps the file's name.
    ReplaceLibraryFootprint {
        /// The `.kicad_mod` text the file holds now.
        expected: String,
        /// The newer complete `.kicad_mod` text.
        text: String,
    },
}
impl Change {
    /// A pure flip of a placement onto `side`: the anchor stays where it is and the placement
    /// angle is negated, which is what mirroring the pad frame about the board plane requires.
    /// `current_mdeg` is the angle the placement carries now.
    pub fn flip(at: Point, current_mdeg: i32, side: Side) -> Self {
        Self::MoveFootprint {
            to: at,
            rotation_mdeg: current_mdeg.checked_neg().unwrap_or(0).rem_euclid(360_000),
            side,
        }
    }

    /// The identity this change introduces, if it authors a new object. Used to
    /// refuse a UUID claimed twice inside one change set.
    pub fn mints(&self) -> Option<&str> {
        match self {
            Self::AddSymbol { uuid, .. }
            | Self::AddLabel { uuid, .. }
            | Self::AddWire { uuid, .. }
            | Self::AddJunction { uuid, .. }
            | Self::AddSegment { uuid, .. }
            | Self::AddVia { uuid, .. }
            | Self::AddFootprint { uuid, .. }
            | Self::AddEdgeCut { uuid, .. }
            | Self::AddZone { uuid, .. }
            | Self::PlaceLibraryFootprint { uuid, .. }
            | Self::AddLibrarySymbol { uuid, .. } => Some(uuid),
            _ => None,
        }
    }

    /// A short operation name.
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Hierarchy(_)=>"edit sheet hierarchy",
            Self::AddSymbol { .. } => "add symbol",
            Self::RemoveSymbol => "remove symbol",
            Self::Substitute{..}=>"substitute component",
            Self::AddLabel { .. } => "add label",
            Self::RemoveLabel => "remove label",
            Self::SetProperty { .. } => "set symbol property",
            Self::MovePlacement { .. } => "move placement",
            Self::AddWire { .. } => "add wire",
            Self::RemoveWire => "remove wire",
            Self::AddJunction { .. } => "add junction",
            Self::RemoveJunction => "remove junction",
            Self::RenameLabel { .. } => "rename label",
            Self::RenameReference { .. } => "rename reference",
            Self::AddFootprint { .. } => "add footprint placement",
            Self::PlaceLibraryFootprint { .. } => "place library footprint",
            Self::Refit{..}=>"refit component",
            Self::MoveFootprint { .. } => "move footprint",
            Self::AddSegment { .. } => "add segment",
            Self::RemoveSegment => "remove segment",
            Self::MoveSegment { .. } => "move segment",
            Self::AddVia { .. } => "add via",
            Self::RemoveVia => "remove via",
            Self::MoveVia { .. } => "move via",
            Self::SetLocked { .. } => "lock or unlock",
            Self::AddZone { .. } => "add zone",
            Self::RemoveZone => "remove zone",
            Self::SetZoneFill { .. } => "fill zone",
            Self::AddEdgeCut { .. } => "add edge cut",
            Self::RemoveGraphic => "remove graphic",
            Self::RemoveFootprint => "remove footprint",
            Self::SetPadNet { .. } => "set pad net",
            Self::AddLibrarySymbol { .. } => "author symbol",
            Self::AddLibraryFootprint { .. } => "author footprint",
            Self::RegisterLibrary { .. } => "register library nickname",
            Self::CopyLibrarySymbol { .. } => "copy library symbol",
            Self::ReplaceLibrarySymbol { .. } => "replace library symbol",
            Self::ReplaceLibraryFootprint { .. } => "replace library footprint",
        }
    }

    /// Whether this change may name a file the project does not carry yet, which it then creates:
    /// a project library, one footprint of it or a library table.
    pub fn creates(&self) -> bool {
        matches!(
            self,
            Self::Hierarchy(_) | Self::AddLibrarySymbol { .. }
                | Self::AddLibraryFootprint { .. }
                | Self::RegisterLibrary { .. }
                | Self::CopyLibrarySymbol { .. }
        )
    }
}

/// One requested edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// Project-relative file name.
    pub file: String,
    /// What it addresses.
    pub target: Target,
    /// What it changes.
    pub change: Change,
}

/// Whether a target admits an edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Support {
    /// The codec can write this target.
    Writable,
    /// The codec refuses, and says where the boundary is.
    ReadOnly {
        /// Why the edit is refused.
        reason: String,
        /// Byte span of the construct that caused it.
        at: Span,
    },
}

/// A construct this codec does not interpret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Boundary {
    /// Head symbol of the construct.
    pub construct: String,
    /// Byte span.
    pub at: Span,
    /// 1-based line.
    pub line: usize,
    /// What it prevents.
    pub reason: String,
}

/// What one open file admits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSupport {
    /// File name.
    pub file: String,
    /// Root construct, for example `kicad_sch`.
    pub kind: String,
    /// Operations this file kind admits.
    pub operations: Vec<&'static str>,
    /// Constructs the codec keeps but does not interpret.
    pub boundaries: Vec<Boundary>,
}

/// The operations a file kind admits.
pub fn operations_for(kind: &str) -> Vec<&'static str> {
    match kind {
        "kicad_sch" => vec![
            "add symbol",
            "remove symbol",
            "set symbol property",
            "move placement",
            "add wire",
            "remove wire",
            "add junction",
            "remove junction",
            "add label",
            "remove label",
            "rename label",
            "rename reference",
            "edit sheet hierarchy",
            "substitute component",
        ],
        "kicad_pcb" => vec![
            "add footprint placement",
            "place library footprint",
            "move footprint",
            "add segment",
            "remove segment",
            "move segment",
            "add via",
            "remove via",
            "add edge cut",
            "remove graphic",
            "remove footprint",
            "set pad net",
            "move via",
            "lock or unlock",
            "add zone",
            "remove zone",
            "fill zone",
        ],
        "kicad_symbol_lib" => vec!["author symbol"],
        "footprint" => vec!["read only: footprints are authored in the library editor"],
        "sym_lib_table" | "fp_lib_table" => vec!["register library nickname"],
        _ => Vec::new(),
    }
}

/// Present what a file admits, including every construct kept but not interpreted.
pub fn file_support(file: &Source) -> FileSupport {
    let kind = file.kind().to_string();
    let mut boundaries = Vec::new();
    for index in file.children(0) {
        let Some(node) = file.node(index) else {
            continue;
        };
        let Some(head) = node.head() else { continue };
        if known(&kind, head) {
            continue;
        }
        if let Some(at) = file.span(index) {
            boundaries.push(Boundary {
                construct: head.to_string(),
                at,
                line: file.line_of(at.start),
                reason: format!(
                    "({head} ...) is kept byte for byte but not interpreted, so edits that could change its meaning are refused"
                ),
            });
        }
    }
    FileSupport {
        file: file.file().to_string(),
        kind: kind.clone(),
        operations: operations_for(&kind),
        boundaries,
    }
}

/// Whether one target admits an edit in this file.
pub fn supported(file: &Source, target: &Target) -> Support {
    let root = Span {
        start: 0,
        end: file.bytes().len(),
    };
    if operations_for(file.kind()).is_empty() {
        return Support::ReadOnly {
            reason: format!(
                "{}: root construct {:?} is outside this codec, so the file stays read-only",
                file.file(),
                file.kind()
            ),
            at: root,
        };
    }
    let index = match locate(file, target) {
        Ok(Some(index)) => index,
        Ok(None) => return Support::Writable,
        Err(reason) => return Support::ReadOnly { reason, at: root },
    };
    let kind = file.kind().to_string();
    // An unknown construct inside the target could change what the edit means.
    if let Some((construct, at)) = first_unknown(file, &kind, index) {
        return Support::ReadOnly {
            reason: format!(
                "{}:{}: {} carries ({construct} ...), which this codec does not interpret; the file is preserved",
                file.file(),
                file.line_of(at.start),
                target.describe()
            ),
            at,
        };
    }
    // An unknown top-level construct that names the target could depend on it.
    if let Some(uuid) = target.uuid() {
        for index in file.children(0) {
            let Some(node) = file.node(index) else {
                continue;
            };
            let Some(head) = node.head() else { continue };
            if known(&kind, head) {
                continue;
            }
            if write(node).contains(uuid)
                && let Some(at) = file.span(index)
            {
                return Support::ReadOnly {
                    reason: format!(
                        "{}:{}: ({head} ...) names {uuid} and is not interpreted here, so editing {} could change its meaning",
                        file.file(),
                        file.line_of(at.start),
                        target.describe()
                    ),
                    at,
                };
            }
        }
    }
    Support::Writable
}

/// The intent a staged change set was checked against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    /// Net name to terminal count, from every reopened schematic.
    pub terminals: BTreeMap<String, usize>,
    /// Placement UUID to schematic symbol UUID, from every reopened board.
    pub bindings: BTreeMap<String, String>,
    /// Copper layer names per reopened board.
    pub layers: BTreeMap<String, Vec<String>>,
    /// Checked coordinates, keyed by `file target`.
    pub coordinates: BTreeMap<String, Point>,
    /// Checked orientations in millidegrees, keyed by `file target`.
    pub orientations: BTreeMap<String, i32>,
    /// Custom rule names per reopened board.
    pub rules: BTreeMap<String, Vec<String>>,
}

/// New bytes for every affected file, with the comparison that accepted them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    /// File name to new bytes.
    pub bytes: BTreeMap<String, Vec<u8>>,
    /// What the reopened bytes were checked to contain.
    pub compared: Comparison,
}

/// Stage a multi-file edit. Every affected file is rewritten, reopened,
/// re-parsed and compared against the intent before anything is committed. On
/// any mismatch nothing is written and `files` is left exactly as it was.
pub fn apply(files: &mut BTreeMap<String, Source>, edits: &[Edit]) -> Result<Staged> {
    if edits.is_empty() {
        return Ok(Staged {
            bytes: BTreeMap::new(),
            compared: Comparison::default(),
        });
    }
    if edits.len() > MAX_EDITS {
        return Err(format!(
            "{} edits exceeds the {MAX_EDITS} limit for one change set",
            edits.len()
        ));
    }
    if let Some(page) = edits.iter().find_map(|edit| match &edit.change {
        Change::Hierarchy(page) => Some(page),
        _ => None,
    }) {
        page.complete(files, edits)?;
    }
    let mut per_file: BTreeMap<String, Vec<&Edit>> = BTreeMap::new();
    // Identities introduced by the change set itself. `fresh` compares against
    // the file as opened, so two edits in one set could otherwise claim the same
    // UUID and neither would see the other.
    let mut minted: BTreeSet<(&str, &str)> = BTreeSet::new();
    for edit in edits {
        if !files.contains_key(&edit.file) && !edit.change.creates() {
            return Err(format!(
                "{}: the change set names a file that is not open",
                edit.file
            ));
        }
        if let Some(uuid) = edit.change.mints()
            && !minted.insert((edit.file.as_str(), uuid))
        {
            return Err(format!(
                "{}: identity {uuid} is claimed twice in one change set; each new object needs a fresh one",
                edit.file
            ));
        }
        per_file.entry(edit.file.clone()).or_default().push(edit);
    }

    let mut staged: BTreeMap<String, Source> = BTreeMap::new();
    for (name, group) in &per_file {
        if let Some(page)=group.iter().find_map(|e|match &e.change{Change::Hierarchy(page)=>Some(page),_=>None}){
            if group.len()!=1 || group[0].target!=Target::Root{return Err("A sheet hierarchy edit cannot be mixed with other edits of the same file".into())}
            staged.insert(name.clone(),page.apply(name,files.get(name))?);
            continue;
        }
        // A file the project does not carry yet starts from what its creating edits need; the
        // footprint's own text is the whole file, so its edit plans nothing further.
        let (opened, is_new) = match files.get(name) {
            Some(source) => (source.clone(), false),
            None => (created(name, group)?, true),
        };
        let source = &opened;
        let mut rewrites = Vec::new();
        // Definitions this group copies into the sheet's `lib_symbols`, once each.
        let mut embedded: BTreeMap<String, Node> = BTreeMap::new();
        for edit in group {
            if is_new && matches!(edit.change, Change::AddLibraryFootprint { .. }) {
                continue;
            }
            match supported(source, &edit.target) {
                Support::Writable => {}
                Support::ReadOnly { reason, at } => {
                    return Err(format!(
                        "{name}: {} is read-only at bytes {}..{}: {reason}",
                        edit.change.operation(),
                        at.start,
                        at.end
                    ));
                }
            }
            if let Change::AddSymbol { lib_id, .. } | Change::Substitute {lib_id,..} = &edit.change
                && definition(source, lib_id).is_none()
                && !embedded.contains_key(lib_id)
            {
                let node = library_definition(files, lib_id).map_err(|why| {
                    format!("{name}: lib_symbols has no definition for {lib_id:?}, and {why}")
                })?;
                let block = source.child_named(0, "lib_symbols").ok_or_else(|| {
                    format!("{name}: the sheet has no lib_symbols block to carry {lib_id:?}")
                })?;
                rewrites.push(Rewrite::Append {
                    parent: block,
                    node: node.clone(),
                });
                embedded.insert(lib_id.clone(), node);
            }
            rewrites.extend(plan(source, edit, &embedded)?);
        }
        let mut candidate = source.clone();
        candidate.rewrite(&rewrites)?;
        staged.insert(name.clone(), candidate);
    }

    // Reopen the staged bytes before committing anything.
    let mut reopened: BTreeMap<String, Source> = BTreeMap::new();
    for (name, candidate) in &staged {
        reopened.insert(name.clone(), Source::parse(name, candidate.bytes())?);
    }
    let mut compared = Comparison::default();
    let mut mismatches = Vec::new();
    for (name, source) in &reopened {
        match source.kind() {
            "kicad_sch" => {
                let sheet = SheetFile::parse(name, source.bytes())?;
                let graph = sheet.graph()?;
                for (index, pins) in graph.groups.iter().enumerate() {
                    let label = graph
                        .names
                        .get(&index)
                        .cloned()
                        .unwrap_or_else(|| format!("{name}#{index}"));
                    compared.terminals.insert(label, pins.len());
                }
            }
            "kicad_pcb" => {
                let board = BoardFile::parse(name, source.bytes())?;
                for placement in board.placements() {
                    if let Some(symbol) = placement.symbol_uuid() {
                        compared
                            .bindings
                            .insert(placement.uuid.clone(), symbol.to_string());
                    }
                }
                compared.layers.insert(name.clone(), board.copper_layers());
                compared.rules.insert(
                    name.clone(),
                    board.rules().iter().map(|r| r.name.clone()).collect(),
                );
            }
            "kicad_symbol_lib" => {
                SymbolLibrary::parse(name, source.bytes())?;
            }
            "footprint" => {
                FootprintFile::parse(name, source.bytes())?;
            }
            "sym_lib_table" | "fp_lib_table" => {
                LibraryTable::parse(name, source.bytes())?;
            }
            other => {
                mismatches.push(format!(
                    "{name}: reopened as unexpected construct {other:?}"
                ));
            }
        }
    }
    for edit in edits {
        let source = reopened
            .get(&edit.file)
            .ok_or_else(|| format!("{}: staged file missing on reopen", edit.file))?;
        verify(source, edit, &mut compared, &mut mismatches)?;
    }
    if !mismatches.is_empty() {
        return Err(format!(
            "staged edit refused; the opened files are unchanged: {}",
            mismatches.join("; ")
        ));
    }

    let mut bytes = BTreeMap::new();
    for (name, source) in staged {
        bytes.insert(name.clone(), source.bytes().to_vec());
        files.insert(name, source);
    }
    Ok(Staged { bytes, compared })
}

/// Byte-for-byte comparison of a no-op save.
pub fn no_op_identical(original: &[u8], written: &[u8]) -> bool {
    original == written
}

/// Where a change came from in a three-way review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Only this side changed it.
    Local,
    /// Only the other program changed it.
    Incoming,
    /// Both sides made the same change.
    Agreed,
}

/// One field that can be reconciled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldChange {
    /// Object identity, which is its UUID.
    pub object: String,
    /// Field name, which is the head symbol of the construct.
    pub field: String,
    /// Value in the base.
    pub from: String,
    /// Value to adopt.
    pub to: String,
    /// Which side it came from.
    pub origin: Origin,
}

/// One field both sides changed differently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldConflict {
    /// Object identity.
    pub object: String,
    /// Field name.
    pub field: String,
    /// Value in the base.
    pub base: String,
    /// Value here.
    pub local: String,
    /// Value in the imported file.
    pub incoming: String,
}

/// The result of reviewing an imported file against its original base.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Review {
    /// Fields that reconcile without a decision.
    pub reconciled: Vec<FieldChange>,
    /// Fields that need a decision.
    pub conflicts: Vec<FieldConflict>,
    /// Objects only this side added.
    pub added_local: Vec<String>,
    /// Objects only the other program added.
    pub added_incoming: Vec<String>,
    /// Objects one side deleted while the other changed them.
    pub removed_conflicts: Vec<String>,
}
impl Review {
    /// True when the import can be adopted with no decision.
    pub fn clean(&self) -> bool {
        self.conflicts.is_empty() && self.removed_conflicts.is_empty()
    }
}

/// Review an imported file against the base it came from and the local edits
/// made since. Fields only one side changed reconcile; fields both sides changed
/// differently become conflicts, which is how a second incompatible move of the
/// same placement is rejected.
pub fn three_way(base: &Source, local: &Source, incoming: &Source) -> Review {
    let (b, l, i) = (fields(base), fields(local), fields(incoming));
    let mut review = Review::default();
    let mut objects: BTreeSet<&String> = BTreeSet::new();
    objects.extend(b.keys());
    objects.extend(l.keys());
    objects.extend(i.keys());
    for object in objects {
        match (b.get(object), l.get(object), i.get(object)) {
            (None, Some(_), None) => review.added_local.push(object.clone()),
            (None, None, Some(_)) => review.added_incoming.push(object.clone()),
            (None, Some(_), Some(_)) => review.added_local.push(object.clone()),
            (Some(base_fields), None, Some(incoming_fields)) => {
                if base_fields != incoming_fields {
                    review.removed_conflicts.push(object.clone());
                }
            }
            (Some(base_fields), Some(local_fields), None) => {
                if base_fields != local_fields {
                    review.removed_conflicts.push(object.clone());
                }
            }
            (Some(_), None, None) | (None, None, None) => {}
            (Some(base_fields), Some(local_fields), Some(incoming_fields)) => {
                let mut names: BTreeSet<&String> = BTreeSet::new();
                names.extend(base_fields.keys());
                names.extend(local_fields.keys());
                names.extend(incoming_fields.keys());
                for field in names {
                    let missing = String::new();
                    let bv = base_fields.get(field).unwrap_or(&missing);
                    let lv = local_fields.get(field).unwrap_or(&missing);
                    let iv = incoming_fields.get(field).unwrap_or(&missing);
                    if lv == iv {
                        if lv != bv {
                            review.reconciled.push(FieldChange {
                                object: object.clone(),
                                field: field.clone(),
                                from: bv.clone(),
                                to: lv.clone(),
                                origin: Origin::Agreed,
                            });
                        }
                        continue;
                    }
                    if lv == bv {
                        review.reconciled.push(FieldChange {
                            object: object.clone(),
                            field: field.clone(),
                            from: bv.clone(),
                            to: iv.clone(),
                            origin: Origin::Incoming,
                        });
                    } else if iv == bv {
                        review.reconciled.push(FieldChange {
                            object: object.clone(),
                            field: field.clone(),
                            from: bv.clone(),
                            to: lv.clone(),
                            origin: Origin::Local,
                        });
                    } else {
                        review.conflicts.push(FieldConflict {
                            object: object.clone(),
                            field: field.clone(),
                            base: bv.clone(),
                            local: lv.clone(),
                            incoming: iv.clone(),
                        });
                    }
                }
            }
        }
    }
    review
}

/// Every identified object and its fields, keyed by UUID. A field is the head
/// symbol of a direct child, and its value is that child written out.
fn fields(source: &Source) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for index in 0..source.len() {
        let Some(uuid) = source.uuid(index) else {
            continue;
        };
        if index == 0 {
            continue;
        }
        let Some(node) = source.node(index) else {
            continue;
        };
        let mut object: BTreeMap<String, String> = BTreeMap::new();
        object.insert(
            "@construct".into(),
            node.head().unwrap_or_default().to_string(),
        );
        for (slot, item) in node.items().iter().enumerate().skip(1) {
            match item {
                Node::Atom(atom) => {
                    object.insert(format!("@{slot}"), atom.text().to_string());
                }
                Node::List(_) => {
                    let Some(head) = item.head() else { continue };
                    if head == "uuid" {
                        continue;
                    }
                    let key = match object.contains_key(head) {
                        true => format!("{head}#{slot}"),
                        false => head.to_string(),
                    };
                    object.insert(key, write(item));
                }
            }
        }
        out.insert(uuid.to_string(), object);
    }
    out
}

/// The node index a target addresses, or `None` when the target is the file root.
fn locate(source: &Source, target: &Target) -> std::result::Result<Option<usize>, String> {
    let find = |uuid: &str| {
        (0..source.len()).find(|index| *index != 0 && source.uuid(*index) == Some(uuid))
    };
    let missing =
        |what: &str, uuid: &str| format!("{}: no {what} with identity {uuid}", source.file());
    Ok(match target {
        Target::Root => None,
        Target::SymbolProperty { uuid, key } => {
            let symbol = find(uuid).ok_or_else(|| missing("symbol", uuid))?;
            let property = source
                .children_named(symbol, "property")
                .into_iter()
                .find(|index| source.node(*index).and_then(|n| n.text(1)) == Some(key.as_str()))
                .ok_or_else(|| {
                    format!(
                        "{}: symbol {uuid} has no property {key:?}",
                        source.where_is(symbol)
                    )
                })?;
            Some(property)
        }
        Target::Pad { footprint, pad } => {
            let placement = find(footprint).ok_or_else(|| missing("placement", footprint))?;
            let node = source
                .children_named(placement, "pad")
                .into_iter()
                .find(|index| source.node(*index).and_then(|n| n.text(1)) == Some(pad.as_str()))
                .ok_or_else(|| {
                    format!(
                        "{}: placement {footprint} has no pad {pad:?}",
                        source.where_is(placement)
                    )
                })?;
            Some(node)
        }
        other => {
            let uuid = other.uuid().unwrap_or_default();
            Some(find(uuid).ok_or_else(|| missing(&other.describe(), uuid))?)
        }
    })
}

/// The first construct inside a subtree this codec does not interpret.
fn first_unknown(source: &Source, kind: &str, index: usize) -> Option<(String, Span)> {
    let node = source.node(index)?;
    let head = node.head().unwrap_or_default().to_string();
    for child in source.children(index) {
        let Some(child_node) = source.node(child) else {
            continue;
        };
        let Some(child_head) = child_node.head() else {
            continue;
        };
        if !known_inside(kind, &head, child_head) {
            return Some((child_head.to_string(), source.span(child)?));
        }
    }
    None
}

/// Top-level constructs this codec interprets, per file kind.
fn known(kind: &str, construct: &str) -> bool {
    let common = matches!(
        construct,
        "version" | "generator" | "generator_version" | "uuid"
    );
    common
        || match kind {
            "kicad_sch" => matches!(
                construct,
                "paper"
                    | "title_block"
                    | "lib_symbols"
                    | "symbol"
                    | "wire"
                    | "bus"
                    | "bus_entry"
                    | "junction"
                    | "no_connect"
                    | "label"
                    | "global_label"
                    | "hierarchical_label"
                    | "netclass_flag"
                    | "sheet"
                    | "sheet_instances"
                    | "symbol_instances"
                    | "text"
                    | "text_box"
                    | "polyline"
                    | "rectangle"
                    | "embedded_fonts"
            ),
            "kicad_pcb" => {
                matches!(
                    construct,
                    "general"
                        | "paper"
                        | "title_block"
                        | "layers"
                        | "setup"
                        | "net"
                        | "footprint"
                        | "segment"
                        | "arc"
                        | "via"
                        | "zone"
                        | "rule"
                        | "group"
                        | "embedded_fonts"
                ) || construct.starts_with("gr_")
                    || construct.starts_with("dimension")
            }
            "kicad_symbol_lib" => matches!(construct, "symbol"),
            "footprint" => {
                matches!(
                    construct,
                    "layer"
                        | "descr"
                        | "tags"
                        | "attr"
                        | "property"
                        | "pad"
                        | "model"
                        | "path"
                        | "sheetname"
                        | "sheetfile"
                        | "at"
                        | "embedded_fonts"
                        | "zone_connect"
                        | "solder_mask_margin"
                        | "solder_paste_margin"
                        | "solder_paste_ratio"
                        | "clearance"
                        | "thermal_width"
                        | "thermal_gap"
                        | "autoplace_cost90"
                        | "autoplace_cost180"
                        | "tedit"
                ) || construct.starts_with("fp_")
            }
            "sym_lib_table" | "fp_lib_table" => matches!(construct, "lib"),
            _ => false,
        }
}

/// Constructs this codec interprets inside one parent construct. The set is the
/// union of the fields every typed construct carries; anything outside it is kept
/// in the bytes and makes an edit to the construct that holds it read-only.
fn known_inside(kind: &str, parent: &str, construct: &str) -> bool {
    const FIELDS: &[&str] = &[
        // Geometry and identity fields shared across constructs.
        "uuid",
        "at",
        "size",
        "pts",
        "xy",
        "stroke",
        "fill",
        "effects",
        "layer",
        "layers",
        "width",
        "start",
        "mid",
        "end",
        "center",
        "radius",
        "length",
        "offset",
        "drill",
        "diameter",
        "color",
        "type",
        "shape",
        "justify",
        "font",
        "thickness",
        "mirror",
        // Naming and binding.
        "net",
        "net_name",
        "name",
        "number",
        "property",
        "unit",
        "lib_id",
        "lib_name",
        "instances",
        "project",
        "path",
        "page",
        "reference",
        "pin",
        "pintype",
        "pinfunction",
        "extends",
        "pin_names",
        "pin_numbers",
        "sheetname",
        "sheetfile",
        "descr",
        "tags",
        "version",
        "generator",
        "generator_version",
        "member",
        "component_classes",
        // Flags.
        "hide",
        "in_bom",
        "on_board",
        "exclude_from_sim",
        "exclude_from_bom",
        "dnp",
        "fields_autoplaced",
        "locked",
        "placed",
        "unlocked",
        "show_name",
        "do_not_autoplace",
        "free",
        "teardrops",
        "remove_unused_layers",
        "keep_end_layers",
        "embedded_fonts",
        "zone_layer_connections",
        "padstack",
        "tenting",
        "die_length",
        "chamfer",
        "chamfer_ratio",
        "rect_delta",
        "primitives",
        "options",
        "anchor",
        "thermal_bridge_angle",
        "private_layers",
        "net_tie_pad_groups",
        "jumper_pad_groups",
        "duplicate_pad_numbers_are_jumpers",
        "allow_soldermask_bridges",
        "exclude_from_pos_files",
        // Clearance and thermal fields a pad or placement may carry.
        "clearance",
        "zone_connect",
        "thermal_width",
        "thermal_gap",
        "thermal_bridge_width",
        "solder_mask_margin",
        "solder_paste_margin",
        "solder_paste_ratio",
        "roundrect_rratio",
        "autoplace_cost90",
        "autoplace_cost180",
        "tedit",
        "model",
        "filled_polygon",
        // A zone's own fields, which the pour and keepout reader interprets.
        "polygon",
        "keepout",
        "connect_pads",
        "min_thickness",
        "filled_areas_thickness",
        "hatch",
        "priority",
        "condition",
        "constraint",
        "severity",
        // Nested bodies this codec reads as typed data.
        "symbol",
        "rectangle",
        "polyline",
        "circle",
        "arc",
        "text",
        "text_box",
        "pad",
        "footprint",
        "wire",
        "bus",
        "junction",
        "label",
        "global_label",
        "hierarchical_label",
        "no_connect",
        "sheet",
        "sheet_instances",
        "symbol_instances",
        "lib_symbols",
        "segment",
        "via",
        "zone",
        "rule",
        "group",
        "paper",
        "title_block",
        "general",
        "setup",
        "netclass_flag",
        "bus_entry",
    ];
    if FIELDS.contains(&construct) {
        return true;
    }
    if construct.starts_with("fp_") || construct.starts_with("gr_") {
        return true;
    }
    // Everything else is judged by the vocabulary of the construct that **encloses** it, and then
    // by the file's own. The two differ: a footprint carries `(attr ...)`, `(descr ...)`,
    // `(tags ...)` and `(model ...)` whether it stands alone in a `.kicad_mod` — where it is the
    // file kind and [`known`] answers for it — or sits inside a `.kicad_pcb`, where the file kind
    // is `kicad_pcb` and those four are not board-level constructs at all. Asking only the file
    // would make every real placement unknown, and so make every real board read-only, because a
    // footprint written by KiCad always carries `(attr ...)`.
    //
    // A parent that states no vocabulary of its own answers `false` for everything but the three
    // common metadata fields, so this only ever widens the set by what the enclosing construct
    // genuinely declares.
    known(parent, construct) || known(kind, construct)
}

/// The definition of `lib_id` the sheet's `lib_symbols` carries.
fn definition<'a>(source: &'a Source, lib_id: &str) -> Option<&'a Node> {
    let block = source.child_named(0, "lib_symbols")?;
    source
        .children_named(block, "symbol")
        .into_iter()
        .filter_map(|index| source.node(index))
        .find(|node| node.text(1) == Some(lib_id))
}

/// The definition `lib_id` (`Nickname:Name`) names in the project's own symbol library, found
/// through `sym-lib-table`, as a sheet's `lib_symbols` carries it: named `Nickname:Name` and
/// without the library's identity. A derived symbol is refused: KiCad flattens it on placement,
/// and this codec does not.
fn library_definition(files: &BTreeMap<String, Source>, lib_id: &str) -> Result<Node> {
    let (nickname, name) = lib_id
        .split_once(':')
        .filter(|(nickname, name)| !nickname.is_empty() && !name.is_empty())
        .ok_or_else(|| format!("{lib_id:?} is not Nickname:Name"))?;
    let table = files
        .get(TableKind::Symbol.file())
        .ok_or("the project has no sym-lib-table to find it in")?;
    let table = LibraryTable::parse(table.file(), table.bytes())?;
    let entry = table
        .entry(nickname)
        .ok_or_else(|| format!("sym-lib-table names no library {nickname:?}"))?;
    let path = table.resolve(entry, Path::new(""))?;
    let file = path
        .to_str()
        .ok_or_else(|| format!("the {nickname} library path is not UTF-8"))?;
    let file = file.trim_start_matches("./");
    let library = files.get(file).ok_or_else(|| {
        format!(
            "{file}, where sym-lib-table puts {nickname}, is not open in the project; accept the \
             library edit that writes it first"
        )
    })?;
    let found = library
        .find(&["kicad_symbol_lib", "symbol"])
        .into_iter()
        .filter_map(|index| library.node(index))
        .find(|node| node.text(1) == Some(name))
        .ok_or_else(|| format!("{file} holds no symbol {name:?}"))?;
    if found.child("extends").is_some() {
        return Err(format!(
            "{file}: {name} derives from another symbol, which KiCad flattens on placement and \
             this codec does not"
        ));
    }
    let mut items: Vec<Node> = found
        .items()
        .iter()
        .filter(|node| node.head() != Some("uuid"))
        .cloned()
        .collect();
    items[1] = Node::Atom(Atom::string(lib_id));
    Ok(Node::List(items))
}

/// The footprint a definition names, when it names one.
fn footprint_of(definition: &Node) -> Option<String> {
    definition
        .children("property")
        .find(|p| p.text(1) == Some("Footprint"))
        .and_then(|p| p.text(2))
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
}

/// The sheets whose `lib_symbols` carries a definition of one of `lib_ids` that differs from the
/// one the project's own library now holds, as `(sheet, lib_id)`: each is an "update from
/// library" pending. A sheet keeps its embedded copy until that update, as KiCad does; a lib_id
/// the library does not hold is not listed. Files that do not parse are left out.
pub fn differing_definitions(
    files: &BTreeMap<String, Vec<u8>>,
    lib_ids: &[String],
) -> Vec<(String, String)> {
    let sources: BTreeMap<String, Source> = files
        .iter()
        .filter(|(name, _)| {
            name.ends_with(".kicad_sch")
                || name.ends_with(".kicad_sym")
                || name.as_str() == TableKind::Symbol.file()
        })
        .filter_map(|(name, bytes)| Some((name.clone(), Source::parse(name, bytes).ok()?)))
        .collect();
    let mut out = Vec::new();
    for lib_id in lib_ids {
        let Ok(library) = library_definition(&sources, lib_id) else {
            continue;
        };
        let library = write(&library);
        for (name, source) in &sources {
            if name.ends_with(".kicad_sch")
                && let Some(embedded) = definition(source, lib_id)
                && write(embedded) != library
            {
                out.push((name.clone(), lib_id.clone()));
            }
        }
    }
    out
}

/// A generated property needs an actual stroke size. A mounting hole has
/// no component body to mark. Its reference remains available to editors
/// without printing a legend across the drill.
fn placement_property(key: &str, text: &str, layer: &str, mechanical: bool) -> Node {
    let number = |s: &str| Node::Atom(Atom::number(s));
    let mut fields = vec![
        Node::Atom(Atom::string(key)),
        Node::Atom(Atom::string(text)),
        Node::list("at", vec![number("0"), number("0"), number("0")]),
        Node::list("layer", vec![Node::Atom(Atom::string(layer))]),
    ];
    if mechanical {
        fields.push(Node::list("hide", vec![Node::Atom(Atom::symbol("yes"))]));
    }
    let font = Node::list("font", vec![
        Node::list("size", vec![number("1"), number("1")]),
        Node::list("thickness", vec![number("0.15")]),
    ]);
    fields.push(Node::list("effects", vec![font]));
    Node::list("property", fields)
}

/// Turn one edit into the byte rewrites that express it.
fn plan(source: &Source, edit: &Edit, embedded: &BTreeMap<String, Node>) -> Result<Vec<Rewrite>> {
    let at = |index: usize| source.where_is(index);
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    let index = locate(source, &edit.target)?;
    match (&edit.change, index) {
        (Change::Substitute{expected,lib_id,footprint,record,order},Some(index))=>{
            if source.kind()!="kicad_sch" || !matches!(&edit.target,Target::Symbol{..}){
                return Err("A substitution names a placed sheet symbol".into())
            }
            if definition(source,lib_id).or_else(||embedded.get(lib_id)).is_none(){
                return Err(format!("Missing replacement definition {lib_id}"))
            }
            let id=source.child_named(index,"lib_id").ok_or("No symbol identifier")?;
            if source.node(id).and_then(|p|p.text(1))!=Some(expected.as_str()){
                return Err(format!("{} · expected {expected} before substitution",at(index)))
            }
            let mut rewrites=vec![Rewrite::Replace{node:id,with:Node::list("lib_id",vec![Node::Atom(Atom::string(lib_id))])}];
            for (key,value) in [("Footprint",footprint),("Ailuros Record",record),("Ailuros Order",order)]{
                let found=source.children_named(index,"property").into_iter().filter(|&i|source.node(i).and_then(|p|p.text(1))==Some(key)).collect::<Vec<_>>();
                match found.as_slice(){
                    [n]=>{
                        let Some(Node::List(values))=source.node(*n) else{return Err(format!("Malformed {key}"))};
                        let mut updated=values.clone();
                        *updated.get_mut(2).ok_or_else(||format!("Missing {key} value"))?=Node::Atom(Atom::string(value));
                        rewrites.push(Rewrite::Replace{node:*n,with:Node::List(updated)});
                    }
                    []=>{
                        let (p,_)=crate::kicad::symbol::read_at(source,index)?;
                        let item=Node::list("property",vec![
                            Node::Atom(Atom::string(key)),Node::Atom(Atom::string(value)),
                            Node::list("at",vec![num(p[0]),num(p[1]),num(0)]),
                            Node::list("effects",vec![
                                Node::list("font",vec![Node::list("size",vec![num(1_270_000),num(1_270_000)])]),
                                Node::list("hide",vec![Node::Atom(Atom::symbol("yes"))])])]);
                        rewrites.push(Rewrite::Append{parent:index,node:item});
                    }
                    _=>return Err(format!("Ambiguous duplicate property {key}"))
                }
            }
            Ok(rewrites)
        }
        (Change::SetProperty { value }, Some(node)) => {
            let current = source
                .node(node)
                .ok_or_else(|| format!("{}: lost property", source.file()))?;
            let Node::List(items) = current else {
                return Err(format!("{}: property is not a list", at(node)));
            };
            if current.text(1) == Some("Reference") && source.kind() == "kicad_sch" {
                return Err(format!(
                    "{}: a reference designator is renamed with its instances (rename \
                     reference), not as a property alone",
                    at(node)
                ));
            }
            let mut next = items.clone();
            if next.len() < 3 {
                return Err(format!("{}: property has no value field", at(node)));
            }
            next[2] = Node::Atom(Atom::string(value.clone()));
            Ok(vec![Rewrite::Replace {
                node,
                with: Node::List(next),
            }])
        }
        (Change::MovePlacement { to, rotation_mdeg }, Some(node)) => {
            let turn = quarter_turn(*rotation_mdeg, &at(node), "symbol placement")?;
            let child = source
                .child_named(node, "at")
                .ok_or_else(|| format!("{}: placement has no (at ...)", at(node)))?;
            Ok(vec![Rewrite::Replace {
                node: child,
                with: Node::list(
                    "at",
                    vec![
                        num(to[0]),
                        num(to[1]),
                        Node::Atom(Atom::number(mdeg_to_deg(turn))),
                    ],
                ),
            }])
        }
        (
            Change::MoveFootprint {
                to,
                rotation_mdeg,
                side,
            },
            Some(node),
        ) => {
            let layer = source
                .child_named(node, "layer")
                .and_then(|i| source.node(i))
                .and_then(|n| n.text(1))
                .ok_or_else(|| format!("{}: placement has no (layer ...)", at(node)))?;
            let current = Side::from_layer(layer).map_err(|why| format!("{}: {why}", at(node)))?;
            let (_, held) = crate::kicad::symbol::read_at(source, node)?;
            // A pad's and a text's angle is their angle on the board, so turning the placement
            // turns them with it: by the difference on the same face, or onto the other face by
            // what is left past the flip's own negated angle.
            let extra = if current == *side {
                i64::from(*rotation_mdeg) - i64::from(held)
            } else {
                i64::from(*rotation_mdeg) + i64::from(held)
            }
            .rem_euclid(360_000) as i32;
            // A flip is a transform of the stored bytes, not a guess: see [`flip`].
            let mut ops = if current == *side {
                turn_items(source, node, extra)?
            } else {
                flip(source, node, *side, extra)?
            };
            let child = source
                .child_named(node, "at")
                .ok_or_else(|| format!("{}: placement has no (at ...)", at(node)))?;
            let mut fields = vec![num(to[0]), num(to[1])];
            if *rotation_mdeg != 0 {
                fields.push(Node::Atom(Atom::number(mdeg_to_deg(*rotation_mdeg))));
            }
            ops.push(Rewrite::Replace {
                node: child,
                with: Node::list("at", fields),
            });
            Ok(ops)
        }
        (Change::RenameReference { reference }, Some(node)) => {
            rename_reference(source, node, reference)
        }
        (Change::RenameLabel { text }, Some(node)) => {
            let current = source
                .node(node)
                .ok_or_else(|| format!("{}: lost label", source.file()))?;
            let Node::List(items) = current else {
                return Err(format!("{}: label is not a list", at(node)));
            };
            if text.trim().is_empty() {
                return Err(format!("{}: a label needs text", at(node)));
            }
            let mut next = items.clone();
            if next.len() < 2 {
                return Err(format!("{}: label has no text field", at(node)));
            }
            next[1] = Node::Atom(Atom::string(text.clone()));
            Ok(vec![Rewrite::Replace {
                node,
                with: Node::List(next),
            }])
        }
        (Change::MoveSegment { start, end }, Some(node)) => {
            if source.node(node).and_then(Node::head) != Some("segment") {
                return Err(format!("{}: move segment addresses a track segment", at(node)));
            }
            let mut ops = Vec::new();
            for (head, point) in [("start", start), ("end", end)] {
                let child = source
                    .child_named(node, head)
                    .ok_or_else(|| format!("{}: segment has no ({head} ...)", at(node)))?;
                ops.push(Rewrite::Replace {
                    node: child,
                    with: Node::list(head, vec![num(point[0]), num(point[1])]),
                });
            }
            Ok(ops)
        }
        (Change::SetPadNet { net }, Some(node)) => {
            let head = source.node(node).and_then(Node::head);
            if !matches!(head, Some("pad" | "segment" | "arc" | "via")) {
                return Err(format!(
                    "{}: set pad net addresses a pad, a track or a via, not ({} ...)",
                    at(node),
                    head.unwrap_or("?")
                ));
            }
            let replacement = Node::list("net", vec![Node::Atom(Atom::string(net.clone()))]);
            match source.child_named(node, "net") {
                Some(child) => Ok(vec![Rewrite::Replace {
                    node: child,
                    with: replacement,
                }]),
                None => Ok(vec![Rewrite::Append {
                    parent: node,
                    node: replacement,
                }]),
            }
        }
        (
            Change::RemoveWire
            | Change::RemoveJunction
            | Change::RemoveSegment
            | Change::RemoveVia
            | Change::RemoveSymbol
            | Change::RemoveLabel,
            Some(node),
        ) => Ok(vec![Rewrite::Delete { node }]),
        (
            Change::AddSymbol {
                lib_id,
                footprint,
                reference,
                value,
                at: anchor,
                rotation_mdeg,
                unit,
                uuid,
            },
            _,
        ) => {
            fresh(source, uuid, "symbol")?;
            if lib_id.trim().is_empty() || reference.trim().is_empty() {
                return Err(format!(
                    "{}: a placed symbol needs a lib_id and a reference designator",
                    source.file()
                ));
            }
            if *unit == 0 {
                return Err(format!(
                    "{}: symbol {reference:?} needs a unit of at least 1",
                    source.file()
                ));
            }
            // The definition has to be present, or the placement would have no
            // pin anchors and the partition would silently lose its terminals.
            let Some(defined) = definition(source, lib_id).or_else(|| embedded.get(lib_id)) else {
                return Err(format!(
                    "{}: lib_symbols has no definition for {lib_id:?}; placing it would leave the terminals unresolvable",
                    source.file()
                ));
            };
            let footprint = footprint.clone().or_else(|| footprint_of(defined));
            // A split symbol places each of its units under one reference: a second placement
            // of a reference is allowed only as another unit of the same symbol.
            let unit_text = unit.to_string();
            if source
                .find(&["kicad_sch", "symbol"])
                .into_iter()
                .filter_map(|index| source.node(index))
                .filter(|node| {
                    node.children("property").any(|p| {
                        p.text(1) == Some("Reference") && p.text(2) == Some(reference.as_str())
                    })
                })
                .any(|node| {
                    node.child("lib_id").and_then(|n| n.text(1)) != Some(lib_id.as_str())
                        || node
                            .child("unit")
                            .and_then(|n| n.text(1))
                            .unwrap_or("1")
                            == unit_text
                })
            {
                return Err(format!(
                    "{}: reference designator {reference:?} is already placed; a new symbol with a reused label cannot inherit the old one, and a further unit of a split symbol must be another unit of the same symbol",
                    source.file()
                ));
            }
            let turn = quarter_turn(*rotation_mdeg, source.file(), "symbol placement")?;
            let (project, path) = sheet_identity(source);
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: symbol_node(&PlacedSymbol {
                    lib_id: lib_id.clone(),
                    reference: reference.clone(),
                    value: value.clone(),
                    at: *anchor,
                    rotation_mdeg: turn,
                    unit: *unit,
                    footprint,
                    uuid: uuid.clone(),
                    project,
                    path,
                }),
            }])
        }
        (
            Change::AddLabel {
                kind,
                text,
                at: anchor,
                rotation_mdeg,
                uuid,
            },
            _,
        ) => {
            fresh(source, uuid, "label")?;
            if text.trim().is_empty() {
                return Err(format!("{}: a label needs text", source.file()));
            }
            let turn = quarter_turn(*rotation_mdeg, source.file(), "label")?;
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: label_node(*kind, text, *anchor, turn, uuid),
            }])
        }
        (Change::AddWire { from, to, uuid }, _) => {
            fresh(source, uuid, "wire")?;
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: wire_node(*from, *to, uuid),
            }])
        }
        (Change::AddJunction { at: point, uuid }, _) => {
            fresh(source, uuid, "junction")?;
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: junction_node(*point, uuid),
            }])
        }
        (
            Change::AddSegment {
                start,
                end,
                width,
                layer,
                net,
                uuid,
            },
            _,
        ) => {
            fresh(source, uuid, "segment")?;
            if *width <= 0 {
                return Err(format!(
                    "{}: a segment needs a positive width",
                    source.file()
                ));
            }
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: crate::kicad::board::segment_node(
                    *start,
                    *end,
                    *width,
                    layer,
                    net.as_deref(),
                    uuid,
                ),
            }])
        }
        (
            Change::AddVia {
                at: point,
                size,
                drill,
                layers,
                net,
                uuid,
            },
            _,
        ) => {
            fresh(source, uuid, "via")?;
            if *size <= 0 || *drill <= 0 || drill >= size {
                return Err(format!(
                    "{}: a via needs a positive hole smaller than its pad",
                    source.file()
                ));
            }
            let mut items = vec![
                Node::list("at", vec![num(point[0]), num(point[1])]),
                Node::list("size", vec![num(*size)]),
                Node::list("drill", vec![num(*drill)]),
                Node::list(
                    "layers",
                    vec![
                        Node::Atom(Atom::string(layers.0.clone())),
                        Node::Atom(Atom::string(layers.1.clone())),
                    ],
                ),
            ];
            if let Some(net) = net {
                items.push(Node::list(
                    "net",
                    vec![Node::Atom(Atom::string(net.clone()))],
                ));
            }
            items.push(Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]));
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: Node::list("via", items),
            }])
        }
        (
            Change::AddFootprint {
                lib_id,
                uuid,
                at: point,
                rotation_mdeg,
                side,
                path,
                reference,
                value,
                pads,
            },
            _,
        ) => {
            fresh(source, uuid, "placement")?;
            if pads.is_empty() {
                return Err(format!(
                    "{}: a placement needs at least one pad",
                    source.file()
                ));
            }
            let mut items = vec![
                Node::Atom(Atom::string(lib_id.clone())),
                Node::list("layer", vec![Node::Atom(Atom::string(side.layer()))]),
                Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]),
            ];
            let mut anchor = vec![num(point[0]), num(point[1])];
            if *rotation_mdeg != 0 {
                anchor.push(Node::Atom(Atom::number(mdeg_to_deg(*rotation_mdeg))));
            }
            items.push(Node::list("at", anchor));
            let mechanical = pads.iter().all(|p| {
                p.kind == crate::kicad::footprint::PadKind::NpThruHole && p.number.is_empty()
            });
            for (key, text, suffix) in [("Reference", reference, "SilkS"), ("Value", value, "Fab")] {
                let layer = format!("{}.{suffix}", side_prefix(*side));
                items.push(placement_property(key, text, &layer, mechanical));
            }
            if let Some(path) = path {
                items.push(Node::list(
                    "path",
                    vec![Node::Atom(Atom::string(path.clone()))],
                ));
            }
            for pad in pads {
                items.push(pad_node(pad, None));
            }
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: Node::list("footprint", items),
            }])
        }
        (Change::Refit{expected,lib_id,text},Some(index))=>{
            let board=BoardFile::parse(source.file(),source.bytes())?;
            let old=board.placements().iter().find(|p|p.node==index).ok_or("Select a board placement")?;
            if old.locked || old.lib_id!=*expected{return Err(format!("{} changed or is locked",old.uuid))}
            let placement=Change::PlaceLibraryFootprint{
                text:text.clone(),lib_id:lib_id.clone(),uuid:old.uuid.clone(),at:old.at,
                rotation_mdeg:old.rotation_mdeg,side:old.side,path:old.path.clone(),
                reference:old.reference().ok_or("Missing placement reference")?.into(),
                value:old.footprint.property("Value").unwrap_or_default().into(),
                nets:old.nets.clone()
            };
            let Node::List(mut parts)=library_placement(source,&placement)? else{return Err("Missing replacement footprint".into())};
            // Retain the pads themselves, after comparing the fitted locations
            // and drills in board axes. Keep any board-only pad attributes.
            let candidate=Source::parse("replacement.kicad_mod",write(&Node::List(parts.clone())).as_bytes())?;
            let new=crate::kicad::footprint::read_footprint(&candidate,0)?;
            if old.footprint.pads.len()!=new.pads.len(){return Err("Different pad count needs a board update".into())}
            let mut seen=BTreeSet::new();
            for node in parts.iter_mut().filter(|n|n.head()==Some("pad")){
                let number=node.text(1).ok_or("Unnumbered replacement pad")?;
                let a=old.footprint.pad(number).ok_or("A replacement pad was added")?;
                let b=new.pad(number).ok_or("A replacement pad was lost")?;
                if !seen.insert(number.to_owned()) || a.at!=b.at || a.rotation_mdeg.rem_euclid(360000)!=b.rotation_mdeg.rem_euclid(360000)
                    || a.shape!=b.shape || a.kind!=b.kind || a.size!=b.size || a.layers!=b.layers || a.drill!=b.drill {
                    return Err(format!("Pad {number} needs fit and routing review"))
                }
                *node=source.node(a.node).ok_or("Original pad missing")?.clone();
            }
            Ok(vec![Rewrite::Replace{node:index,with:Node::List(parts)}])
        }
        (change @ Change::PlaceLibraryFootprint { uuid, .. }, _) => {
            if source.kind() != "kicad_pcb" {
                return Err(format!(
                    "{}: a library footprint is placed on a .kicad_pcb board, not in {:?}",
                    source.file(),
                    source.kind()
                ));
            }
            fresh(source, uuid, "placement")?;
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: library_placement(source, change)?,
            }])
        }
        (Change::AddLibrarySymbol { draft, uuid }, None) => {
            if source.kind() != "kicad_symbol_lib" {
                return Err(format!(
                    "{}: a symbol is authored in a .kicad_sym library, not in {:?}",
                    source.file(),
                    source.kind()
                ));
            }
            let library = SymbolLibrary::parse(source.file(), source.bytes())?;
            library.check_draft(draft)?;
            fresh(source, uuid, "symbol")?;
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: definition_node(draft, Some(uuid)),
            }])
        }
        (
            Change::CopyLibrarySymbol {
                definition,
                name,
                footprint,
            },
            None,
        ) => {
            if source.kind() != "kicad_symbol_lib" {
                return Err(format!(
                    "{}: a symbol is kept in a .kicad_sym library, not in {:?}",
                    source.file(),
                    source.kind()
                ));
            }
            let library = SymbolLibrary::parse(source.file(), source.bytes())?;
            if !library.writable() {
                return Err(format!(
                    "{}: library version {} is newer than this codec; it stays read-only",
                    source.file(),
                    library.version()
                ));
            }
            if library.symbols().iter().any(|s| s.name == *name) {
                return Err(format!(
                    "{}: already holds a symbol {name:?}; a kept copy needs a name of its own",
                    source.file()
                ));
            }
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: copied_definition(definition, name, footprint)?,
            }])
        }
        (
            Change::ReplaceLibrarySymbol {
                expected,
                definition,
                name,
                footprint,
            },
            None,
        ) => {
            if source.kind() != "kicad_symbol_lib" {
                return Err(format!(
                    "{}: a kept symbol is replaced in a .kicad_sym library, not in {:?}",
                    source.file(),
                    source.kind()
                ));
            }
            let library = SymbolLibrary::parse(source.file(), source.bytes())?;
            if !library.writable() {
                return Err(format!(
                    "{}: library version {} is newer than this codec; it stays read-only",
                    source.file(),
                    library.version()
                ));
            }
            let index = source
                .children_named(0, "symbol")
                .into_iter()
                .find(|&index| source.node(index).and_then(|n| n.text(1)) == Some(name.as_str()))
                .ok_or_else(|| {
                    format!("{}: holds no kept symbol {name:?} to update", source.file())
                })?;
            let held = source.node(index).map(write).unwrap_or_default();
            if held != *expected {
                return Err(format!(
                    "{}: symbol {name:?} was changed in the library since it was kept; the update \
                     would write over that change, so it is refused",
                    source.file()
                ));
            }
            Ok(vec![Rewrite::Replace {
                node: index,
                with: copied_definition(definition, name, footprint)?,
            }])
        }
        (Change::ReplaceLibraryFootprint { expected, text }, None) => {
            if source.kind() != "footprint" {
                return Err(format!(
                    "{}: a library footprint is replaced in its .kicad_mod, not in {:?}",
                    source.file(),
                    source.kind()
                ));
            }
            if source.bytes() != expected.as_bytes() {
                return Err(format!(
                    "{}: the footprint was changed since it was kept; the update would write over \
                     that change, so it is refused",
                    source.file()
                ));
            }
            let held = FootprintFile::parse(source.file(), source.bytes())?;
            let newer = FootprintFile::parse(source.file(), text.as_bytes())?;
            if newer.footprint().name != held.footprint().name {
                return Err(format!(
                    "{}: the newer footprint is named {:?}, and KiCad finds this one as {:?}",
                    source.file(),
                    newer.footprint().name,
                    held.footprint().name
                ));
            }
            if !newer.writable() {
                return Err(format!(
                    "{}: the newer footprint declares a version newer than this codec",
                    source.file()
                ));
            }
            Ok(vec![Rewrite::Replace {
                node: 0,
                with: newer.source().root().clone(),
            }])
        }
        (Change::AddLibraryFootprint { .. }, None) => Err(format!(
            "{}: this footprint already exists; writing over it would change its identity, so a new \
             footprint needs a name of its own",
            source.file()
        )),
        (Change::RegisterLibrary { kind }, None) => {
            if source.kind() != kind.head() {
                return Err(format!(
                    "{}: the {} nickname is registered in a {}, not in {:?}",
                    source.file(),
                    LibraryEntry::ailuros(*kind).name,
                    kind.file(),
                    source.kind()
                ));
            }
            let table = LibraryTable::parse(source.file(), source.bytes())?;
            let entry = LibraryEntry::ailuros(*kind);
            match table.entry(&entry.name) {
                Some(existing) if existing.uri == entry.uri && existing.kind == entry.kind => {
                    Ok(Vec::new())
                }
                Some(existing) => Err(format!(
                    "{}: nickname {:?} already resolves to {:?}; refusing to redirect it to {:?}",
                    source.file(),
                    entry.name,
                    existing.uri,
                    entry.uri
                )),
                None if !table.writable() => Err(format!(
                    "{}: table version {} is newer than this codec; it stays read-only",
                    source.file(),
                    table.version()
                )),
                None if table.entries().len() >= MAX_ENTRIES => Err(format!(
                    "{}: nickname limit {MAX_ENTRIES} reached",
                    source.file()
                )),
                None => Ok(vec![Rewrite::Append {
                    parent: 0,
                    node: entry.node(),
                }]),
            }
        }
        (Change::MoveVia { to }, Some(node)) => {
            if source.node(node).and_then(Node::head) != Some("via") {
                return Err(format!("{}: move via addresses a via", at(node)));
            }
            let child = source
                .child_named(node, "at")
                .ok_or_else(|| format!("{}: via has no (at ...)", at(node)))?;
            Ok(vec![Rewrite::Replace {
                node: child,
                with: Node::list("at", vec![num(to[0]), num(to[1])]),
            }])
        }
        (Change::SetLocked { locked }, Some(node)) => {
            let current = source
                .node(node)
                .ok_or_else(|| format!("{}: lost item", source.file()))?;
            if !matches!(current.head(), Some("segment" | "arc" | "via" | "zone")) {
                return Err(format!(
                    "{}: lock addresses a track, a via or a zone, not ({} ...)",
                    at(node),
                    current.head().unwrap_or("?")
                ));
            }
            let flag = Node::list("locked", vec![Node::Atom(Atom::symbol("yes"))]);
            let bare = current
                .items()
                .iter()
                .skip(1)
                .any(|i| matches!(i, Node::Atom(a) if !a.quoted() && a.text() == "locked"));
            if bare {
                // The older bare token: rebuild the item without it.
                let mut items: Vec<Node> = current
                    .items()
                    .iter()
                    .enumerate()
                    .filter(|(k, i)| {
                        *k == 0
                            || !matches!(i, Node::Atom(a) if !a.quoted() && a.text() == "locked")
                    })
                    .map(|(_, i)| i.clone())
                    .collect();
                if *locked {
                    items.push(flag);
                }
                return Ok(vec![Rewrite::Replace {
                    node,
                    with: Node::List(items),
                }]);
            }
            Ok(match (source.child_named(node, "locked"), *locked) {
                (Some(child), true) => vec![Rewrite::Replace { node: child, with: flag }],
                (Some(child), false) => vec![Rewrite::Delete { node: child }],
                (None, true) => vec![Rewrite::Append { parent: node, node: flag }],
                (None, false) => Vec::new(),
            })
        }
        (Change::RemoveZone, Some(node)) => match source.node(node).and_then(Node::head) {
            Some("zone") => Ok(vec![Rewrite::Delete { node }]),
            other => Err(format!(
                "{}: remove zone addresses a zone, not ({} ...)",
                at(node),
                other.unwrap_or("?")
            )),
        },
        (Change::SetZoneFill { fills }, Some(node)) => {
            let current = source
                .node(node)
                .ok_or_else(|| format!("{}: lost zone", source.file()))?;
            if current.head() != Some("zone") {
                return Err(format!("{}: fill zone addresses a zone", at(node)));
            }
            if current.child("keepout").is_some() {
                return Err(format!("{}: a keepout is never filled", at(node)));
            }
            let board = BoardFile::parse(source.file(), source.bytes())?;
            let zone = board
                .zones()
                .iter()
                .find(|z| z.node == node)
                .ok_or_else(|| format!("{}: the zone does not read as one", at(node)))?;
            let layers = zone.copper_layers(&board.copper_layers());
            let mut items: Vec<Node> = Vec::new();
            for item in current.items() {
                match item.head() {
                    Some("filled_polygon") => continue,
                    // A fill written is a zone filled.
                    Some("fill") if item.text(1) != Some("yes") => {
                        let mut fill = vec![
                            Node::Atom(Atom::symbol("fill")),
                            Node::Atom(Atom::symbol("yes")),
                        ];
                        fill.extend(
                            item.items()
                                .iter()
                                .skip(1)
                                .filter(|i| matches!(i, Node::List(_)))
                                .cloned(),
                        );
                        items.push(Node::List(fill));
                    }
                    _ => items.push(item.clone()),
                }
            }
            for (layer, points) in fills {
                if !layers.contains(layer) {
                    return Err(format!(
                        "{}: a fill on {layer} lies off the zone's layers {}",
                        at(node),
                        layers.join(", ")
                    ));
                }
                if points.len() < 3 || !points.iter().copied().all(crate::valid_point) {
                    return Err(format!("{}: a fill polygon needs 3 points on the board", at(node)));
                }
                items.push(crate::kicad::pour::filled_node(layer, points));
            }
            Ok(vec![Rewrite::Replace {
                node,
                with: Node::List(items),
            }])
        }
        (Change::AddZone { zone, uuid }, None) => {
            if source.kind() != "kicad_pcb" {
                return Err(format!(
                    "{}: a zone is drawn on a .kicad_pcb board, not in {:?}",
                    source.file(),
                    source.kind()
                ));
            }
            fresh(source, uuid, "zone")?;
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: crate::kicad::pour::zone_node(zone, uuid)
                    .map_err(|why| format!("{}: {why}", source.file()))?,
            }])
        }
        (Change::AddEdgeCut { shape, uuid }, _) => {
            if source.kind() != "kicad_pcb" {
                return Err(format!(
                    "{}: an edge cut is drawn on a .kicad_pcb board, not in {:?}",
                    source.file(),
                    source.kind()
                ));
            }
            fresh(source, uuid, "graphic")?;
            Ok(vec![Rewrite::Append {
                parent: 0,
                node: edge_cut_node(shape, uuid)
                    .map_err(|why| format!("{}: {why}", source.file()))?,
            }])
        }
        (Change::RemoveFootprint, Some(node)) => match source.node(node).and_then(Node::head) {
            Some("footprint") => Ok(vec![Rewrite::Delete { node }]),
            other => Err(format!(
                "{}: remove footprint addresses a placement, not ({} ...)",
                at(node),
                other.unwrap_or("?")
            )),
        },
        (Change::RemoveGraphic, Some(node)) => match source.node(node).and_then(Node::head) {
            Some(head) if head.starts_with("gr_") => Ok(vec![Rewrite::Delete { node }]),
            other => Err(format!(
                "{}: remove graphic addresses a board graphic, not ({} ...)",
                at(node),
                other.unwrap_or("?")
            )),
        },
        (
            change @ (Change::Hierarchy(_)
            | Change::AddLibrarySymbol { .. }
            | Change::AddZone { .. }
            | Change::AddLibraryFootprint { .. }
            | Change::RegisterLibrary { .. }
            | Change::CopyLibrarySymbol { .. }
            | Change::ReplaceLibrarySymbol { .. }
            | Change::ReplaceLibraryFootprint { .. }),
            Some(node),
        ) => Err(format!(
            "{}: {} addresses the file root, not one object in it",
            at(node),
            change.operation()
        )),
        // Every change has an arm above for a target that was found, and each of those checks
        // the node it was given and refuses a target of the wrong kind by name itself, so the
        // only case left is a target the file does not contain at all.
        (change, None) => Err(format!(
            "{}: {} needs a target that exists in the file",
            source.file(),
            change.operation()
        )),
    }
}

/// The `(reference ...)` nodes that name the placed symbol `node`: one per path of its own
/// `(instances (project ... (path ... (reference ...))))`, and one per legacy root
/// `(symbol_instances (path ".../<uuid>" (reference ...)))` entry that ends at it.
fn reference_nodes(source: &Source, node: usize) -> Vec<usize> {
    let mut found = Vec::new();
    for instances in source.children_named(node, "instances") {
        for project in source.children_named(instances, "project") {
            for path in source.children_named(project, "path") {
                found.extend(source.children_named(path, "reference"));
            }
        }
    }
    if let Some(uuid) = source.uuid(node) {
        let tail = format!("/{uuid}");
        for legacy in source.children_named(0, "symbol_instances") {
            for path in source.children_named(legacy, "path") {
                let ends_here = source
                    .node(path)
                    .and_then(|n| n.text(1))
                    .is_some_and(|p| p.ends_with(&tail));
                if ends_here {
                    found.extend(source.children_named(path, "reference"));
                }
            }
        }
    }
    found
}

/// The rewrites of [`Change::RenameReference`] on the placed symbol `node`.
fn rename_reference(source: &Source, node: usize, reference: &str) -> Result<Vec<Rewrite>> {
    let at = |index: usize| source.where_is(index);
    let symbol = source
        .node(node)
        .ok_or_else(|| format!("{}: lost symbol", source.file()))?;
    if source.kind() != "kicad_sch" || symbol.head() != Some("symbol") {
        return Err(format!(
            "{}: rename reference addresses a placed symbol of a sheet",
            at(node)
        ));
    }
    if reference.trim().is_empty() || reference.trim() != reference {
        return Err(format!(
            "{}: a reference designator is a name without surrounding blanks, not {reference:?}",
            at(node)
        ));
    }
    let property = source
        .children_named(node, "property")
        .into_iter()
        .find(|p| source.node(*p).and_then(|n| n.text(1)) == Some("Reference"))
        .ok_or_else(|| format!("{}: the symbol has no Reference property", at(node)))?;
    let old = source
        .node(property)
        .and_then(|n| n.text(2))
        .unwrap_or_default();
    if old == reference {
        return Err(format!("{}: the symbol is already {reference:?}", at(node)));
    }
    let lib_id = symbol.child("lib_id").and_then(|n| n.text(1));
    let unit = symbol.child("unit").and_then(|n| n.text(1)).unwrap_or("1");
    // The rule a placement follows ([`Change::AddSymbol`]): one reference is one part, carried
    // again only by a further unit of the same symbol.
    let clash = source
        .find(&["kicad_sch", "symbol"])
        .into_iter()
        .filter(|index| *index != node)
        .filter_map(|index| source.node(index))
        .find(|other| {
            other
                .children("property")
                .any(|p| p.text(1) == Some("Reference") && p.text(2) == Some(reference))
                && (other.child("lib_id").and_then(|n| n.text(1)) != lib_id
                    || other.child("unit").and_then(|n| n.text(1)).unwrap_or("1") == unit)
        });
    if clash.is_some() {
        return Err(format!(
            "{}: reference designator {reference:?} is already another part of this sheet",
            at(node)
        ));
    }
    let Some(Node::List(items)) = source.node(property) else {
        return Err(format!("{}: the Reference property is not a list", at(property)));
    };
    if items.len() < 3 {
        return Err(format!("{}: the Reference property has no value", at(property)));
    }
    let mut renamed = items.clone();
    renamed[2] = Node::Atom(Atom::string(reference));
    let mut ops = vec![Rewrite::Replace {
        node: property,
        with: Node::List(renamed),
    }];
    for named in reference_nodes(source, node) {
        ops.push(Rewrite::Replace {
            node: named,
            with: Node::list("reference", vec![Node::Atom(Atom::string(reference))]),
        });
    }
    Ok(ops)
}

/// The project name and sheet instance path a new `(instances ...)` entry must
/// name. Both are taken from the sheet being written into: the path from its own
/// `(uuid ...)`, the project from whatever its existing placements already say,
/// falling back to the file's own stem for a sheet that has no placements yet.
fn sheet_identity(source: &Source) -> (String, String) {
    let path = match source.uuid(0) {
        Some(uuid) => format!("/{uuid}"),
        None => "/".to_string(),
    };
    let declared = source
        .find(&["kicad_sch", "symbol", "instances", "project"])
        .into_iter()
        .find_map(|index| {
            source
                .node(index)
                .and_then(|n| n.text(1))
                .map(str::to_string)
        });
    let project = declared.unwrap_or_else(|| {
        source
            .file()
            .rsplit('/')
            .next()
            .unwrap_or(source.file())
            .trim_end_matches(".kicad_sch")
            .to_string()
    });
    (project, path)
}

/// The KiCad layer facing the other way: `F.Cu` and `B.Cu`, `F.Mask` and `B.Mask`, and every
/// other `F.`/`B.` pair. A wildcard such as `*.Cu` and a side-less layer such as `Edge.Cuts`
/// mean the same on either face and are returned unchanged.
pub fn opposite_layer(layer: &str) -> String {
    match layer.split_once('.') {
        Some(("F", rest)) => format!("B.{rest}"),
        Some(("B", rest)) => format!("F.{rest}"),
        _ => layer.to_string(),
    }
}

/// Exact millimetre text with its sign reversed; `0` stays `0`.
fn negated_mm(text: &str, whence: &str) -> Result<String> {
    Ok(nm_to_mm(-mm_to_nm(text, whence)?))
}
/// Exact degree text with its sign reversed, normalised into `[0, 360)`.
fn negated_deg(text: &str, whence: &str) -> Result<String> {
    let mdeg = crate::kicad::deg_to_mdeg(text, whence)?;
    Ok(mdeg_to_deg(
        mdeg.checked_neg().unwrap_or(0).rem_euclid(360_000),
    ))
}

/// Mirror one `(at x y [angle])` about the board plane: `x` keeps its exact source text, `y`
/// changes sign and the angle, when the construct states one, is negated. The field count is
/// kept, so a construct that wrote no angle still writes none and flipping twice is exact. A
/// `by` other than zero turns the mirrored angle that much further, written always.
fn mirrored_at(source: &Source, node: usize, whence: &str, by: i32) -> Result<Node> {
    let items = source
        .node(node)
        .map(Node::items)
        .ok_or_else(|| format!("{whence}: lost (at ...)"))?;
    let x = items
        .get(1)
        .cloned()
        .ok_or_else(|| format!("{whence}: (at ...) has no x"))?;
    let y = items
        .get(2)
        .and_then(|n| match n {
            Node::Atom(a) => Some(a.text()),
            Node::List(_) => None,
        })
        .ok_or_else(|| format!("{whence}: (at ...) has no y"))?;
    let mut fields = vec![x, Node::Atom(Atom::number(negated_mm(y, whence)?))];
    if by != 0 {
        let (held, rest) = held_angle(items, whence)?;
        let angle = (-i64::from(held) + i64::from(by)).rem_euclid(360_000) as i32;
        fields.push(Node::Atom(Atom::number(mdeg_to_deg(angle))));
        fields.extend(items.iter().skip(rest).cloned());
    } else if let Some(Node::Atom(angle)) = items.get(3) {
        fields.push(Node::Atom(Atom::number(negated_deg(angle.text(), whence)?)));
    }
    Ok(Node::list("at", fields))
}

/// The angle an `(at x y [angle] [unlocked])`'s `items` state, in millidegrees (zero when none),
/// and the index of the first field after it.
fn held_angle(items: &[Node], whence: &str) -> Result<(i32, usize)> {
    match items.get(3) {
        Some(Node::Atom(angle)) if angle.text() != "unlocked" => {
            Ok((crate::kicad::deg_to_mdeg(angle.text(), whence)?, 4))
        }
        _ => Ok((0, 3)),
    }
}

/// One `(at x y [angle])` of a pad or a text inside a placement turned `by` further, the angle
/// written always: inside a board that angle is the one on the board, which a turn of the
/// placement turns with it (see [`turned`]). The position, in the footprint's frame, stays.
fn turned_at(source: &Source, node: usize, by: i32, whence: &str) -> Result<Node> {
    let items = source
        .node(node)
        .map(Node::items)
        .ok_or_else(|| format!("{whence}: lost (at ...)"))?;
    if items.len() < 3 {
        return Err(format!("{whence}: (at ...) has no x and y"));
    }
    let (held, rest) = held_angle(items, whence)?;
    let angle = (i64::from(held) + i64::from(by)).rem_euclid(360_000) as i32;
    let mut fields = vec![
        items[1].clone(),
        items[2].clone(),
        Node::Atom(Atom::number(mdeg_to_deg(angle))),
    ];
    fields.extend(items.iter().skip(rest).cloned());
    Ok(Node::list("at", fields))
}

/// The rewrites that turn every pad and text of placement `node` by `by` on the face it is on.
fn turn_items(source: &Source, node: usize, by: i32) -> Result<Vec<Rewrite>> {
    let mut ops = Vec::new();
    if by == 0 {
        return Ok(ops);
    }
    for child in source.children(node) {
        if !matches!(
            source.node(child).and_then(Node::head),
            Some("pad" | "property" | "fp_text")
        ) {
            continue;
        }
        if let Some(anchor) = source.child_named(child, "at") {
            let whence = source.where_is(anchor);
            ops.push(inline(
                source,
                anchor,
                turned_at(source, anchor, by, &whence)?,
                "at",
            )?);
        }
    }
    Ok(ops)
}

/// Mirror a `(head x y ...)` coordinate about the board plane: `x` keeps its exact source text,
/// `y` changes sign, and any further field is kept exactly as written. The field count is kept,
/// so flipping twice is exact. Used for every local point a footprint states — `start`, `mid`,
/// `end`, `center`, a polygon's `xy`, a drill `offset` and a trapezoid's `rect_delta`.
fn mirrored_xy(source: &Source, node: usize, whence: &str) -> Result<Node> {
    let current = source
        .node(node)
        .ok_or_else(|| format!("{whence}: lost the coordinate"))?;
    let head = current
        .head()
        .ok_or_else(|| format!("{whence}: the coordinate has no head symbol"))?
        .to_owned();
    let items = current.items();
    let x = items
        .get(1)
        .cloned()
        .ok_or_else(|| format!("{whence}: ({head} ...) has no x"))?;
    let y = items
        .get(2)
        .and_then(|n| match n {
            Node::Atom(a) => Some(a.text()),
            Node::List(_) => None,
        })
        .ok_or_else(|| format!("{whence}: ({head} ...) has no y"))?;
    let mut fields = vec![x, Node::Atom(Atom::number(negated_mm(y, whence)?))];
    fields.extend(items.iter().skip(3).cloned());
    Ok(Node::list(&head, fields))
}

/// A `(layer ...)` whose name faces the other way. Any further token, such as the `knockout`
/// flag a text layer may carry, is kept exactly as written.
fn mirrored_layer(source: &Source, node: usize, whence: &str) -> Result<Node> {
    let items = source
        .node(node)
        .map(Node::items)
        .ok_or_else(|| format!("{whence}: lost (layer ...)"))?;
    let name = match items.get(1) {
        Some(Node::Atom(a)) => a,
        _ => return Err(format!("{whence}: (layer ...) has no name")),
    };
    let facing = opposite_layer(name.text());
    let mut fields = vec![Node::Atom(if name.quoted() {
        Atom::string(facing)
    } else {
        Atom::symbol(facing)
    })];
    fields.extend(items.iter().skip(2).cloned());
    Ok(Node::list("layer", fields))
}

/// A [`Rewrite::Replace`] of a node that shares its line with the construct that opened it.
///
/// `Replace` writes its replacement behind the indentation of the line the node starts on, so
/// rewriting a node that opens its own line would write that indentation a second time and the
/// next flip a third. Flipping twice returns the file byte for byte, so a field that owns its
/// line is refused by name instead of reflowed.
fn inline(source: &Source, node: usize, with: Node, construct: &str) -> Result<Rewrite> {
    let span = source
        .span(node)
        .ok_or_else(|| format!("{}: lost ({construct} ...)", source.file()))?;
    let bytes = source.bytes();
    let line = bytes[..span.start]
        .iter()
        .rposition(|b| *b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    if bytes[line..span.start]
        .iter()
        .all(|b| matches!(b, b' ' | b'\t'))
    {
        return Err(format!(
            "{}: ({construct} ...) opens its own line, and rewriting it where it sits would reflow the file, so flipping twice would no longer return these bytes",
            source.where_is(node)
        ));
    }
    Ok(Rewrite::Replace { node, with })
}

/// How back-side text is marked in a `(justify ...)` list.
const MIRROR: &str = "mirror";

/// A fragment spliced in place of a node exactly as written. The writer emits a bare symbol
/// atom verbatim, which is how a sibling is inserted beside a construct without reflowing the
/// line they share; the whole file is re-parsed before any of it is committed.
fn verbatim(text: String) -> Node {
    Node::Atom(Atom::symbol(text))
}

/// The rewrites that move one text construct between the two faces: back-side text carries
/// `mirror` in its `(justify ...)`, front-side text does not. The reference board shows it —
/// R1 and R2 on `B.Cu` justify their reference and value `mirror`, J1 on `F.Cu` does not.
/// `text` is any construct that holds an `(effects ...)`: a footprint `property` or an
/// `fp_text`.
///
/// Every way of adding the marker is reversed exactly by the way of removing it. A marker added
/// beside an existing field is deleted from the line they share; an `(effects ...)` added as a
/// new last child is deleted with the line it opened, which is why removing the marker from an
/// `(effects ...)` that holds nothing else deletes the whole construct rather than leaving an
/// empty one behind.
fn flip_text(source: &Source, text: usize, to_back: bool) -> Result<Vec<Rewrite>> {
    let marker = || Node::list("justify", vec![Node::Atom(Atom::symbol(MIRROR))]);
    let Some(effects) = source.child_named(text, "effects") else {
        if !to_back {
            return Ok(Vec::new());
        }
        // A text with no effects at all gets one as a new last child. `Append` opens a line and
        // `Delete` takes that line back, so the two are exact inverses; writing the marker
        // beside the last field instead would collide with the layer rewrite on that same node.
        return Ok(vec![Rewrite::Append {
            parent: text,
            node: Node::list("effects", vec![marker()]),
        }]);
    };
    match source.child_named(effects, "justify") {
        Some(justify) => {
            let Some(node) = source.node(justify) else {
                return Ok(Vec::new());
            };
            let mut tokens: Vec<&str> = node
                .items()
                .iter()
                .skip(1)
                .filter_map(|i| match i {
                    Node::Atom(a) => Some(a.text()),
                    Node::List(_) => None,
                })
                .collect();
            let marked = tokens.iter().any(|t| *t == MIRROR);
            if marked == to_back {
                return Ok(Vec::new());
            }
            if to_back {
                tokens.push(MIRROR);
            } else {
                tokens.retain(|t| *t != MIRROR);
            }
            if tokens.is_empty() {
                // An effects that stated nothing but the marker was added by a flip, so the
                // reverse takes the whole construct with it.
                let only = source.node(effects).is_some_and(|n| {
                    n.items()
                        .iter()
                        .filter(|i| matches!(i, Node::List(_)))
                        .count()
                        == 1
                });
                return Ok(vec![Rewrite::Delete {
                    node: if only { effects } else { justify },
                }]);
            }
            Ok(vec![inline(
                source,
                justify,
                Node::list(
                    "justify",
                    tokens
                        .into_iter()
                        .map(|t| Node::Atom(Atom::symbol(t)))
                        .collect(),
                ),
                "justify",
            )?])
        }
        None if to_back => {
            // The marker goes beside the last field of the effects, on the line they already
            // share, so removing it again restores these bytes exactly.
            match source.children(effects).last() {
                Some(&last) => match source.node(last) {
                    Some(node) => Ok(vec![inline(
                        source,
                        last,
                        verbatim(format!("{} {}", write(node), write(&marker()))),
                        "justify",
                    )?]),
                    None => Ok(Vec::new()),
                },
                None => Ok(vec![Rewrite::Append {
                    parent: effects,
                    node: marker(),
                }]),
            }
        }
        None => Ok(Vec::new()),
    }
}

/// Footprint children a flip leaves exactly as they are: identity, binding, flags and the
/// process settings, none of which states a side or a local coordinate.
const FLIP_NEUTRAL: &[&str] = &[
    "uuid",
    "path",
    "attr",
    "descr",
    "tags",
    "sheetname",
    "sheetfile",
    "version",
    "generator",
    "generator_version",
    "tedit",
    "locked",
    "placed",
    "unlocked",
    "zone_connect",
    "solder_mask_margin",
    "solder_paste_margin",
    "solder_paste_ratio",
    "clearance",
    "thermal_width",
    "thermal_gap",
    "autoplace_cost90",
    "autoplace_cost180",
    "embedded_fonts",
    "component_classes",
    "net_tie_pad_groups",
    "duplicate_pad_numbers_are_jumpers",
];
/// Children of a footprint graphic or a pad primitive that a flip leaves exactly as they are:
/// the stroke, the fill, the identity and the flags, none of which states a side, a local
/// coordinate or an angle.
const GRAPHIC_NEUTRAL: &[&str] = &[
    "uuid", "tstamp", "stroke", "width", "fill", "locked", "unlocked", "hide",
];
/// Pad children a flip leaves exactly as they are. A drill is a hole through the board, so its
/// size is the same from either face; only its offset from the pad centre follows the mirror.
/// `options` states the anchor shape and the clearance mode of a custom pad, neither of which
/// names a side, a coordinate or an angle.
const PAD_NEUTRAL: &[&str] = &[
    "uuid",
    "net",
    "size",
    "options",
    "pintype",
    "pinfunction",
    "roundrect_rratio",
    "die_length",
    "solder_mask_margin",
    "solder_paste_margin",
    "solder_paste_ratio",
    "clearance",
    "zone_connect",
    "thermal_width",
    "thermal_gap",
    "thermal_bridge_width",
    "locked",
    "remove_unused_layers",
    "keep_end_layers",
    "tenting",
    "padstack",
    "zone_layer_connections",
];

/// The rewrites that flip the placement at `node` onto `side`, every pad and text turned `by`
/// further past the mirror (zero for a plain flip, whose placement angle is the negated one).
///
/// KiCad stores a back-side placement with the mirror already applied to its contents, so the
/// flip is a transform of the stored bytes and nothing has to be guessed: every local y changes
/// sign, every local angle is negated, every layer becomes the one facing the other way, and
/// back-side text carries `(justify mirror)`.
///
/// The reference board states the whole transform. `Ailuros.pretty/R_Test.kicad_mod` draws pad
/// 2 at (0, -2.54) on `F.Cu`, `F.Paste` and `F.Mask`, with `Reference` at (0, 2) on `F.SilkS`
/// and `Value` at (0, -4.54) on `F.Fab`. The same footprint placed as R1 on `B.Cu` in
/// `divider.kicad_pcb` carries pad 2 at (0, 2.54) on `B.Cu`, `B.Paste` and `B.Mask`, with
/// `Reference` at (0, -2) on `B.SilkS` and `Value` at (0, 4.54) on `B.Fab`, each justified
/// `mirror`. Every y is the negative of the library's and every layer is its opposite.
///
/// Silkscreen, courtyard, fabrication and assembly geometry takes the same transform as the
/// copper: `fp_line`, `fp_rect` and `fp_circle` mirror their `start`, `end` and `center`;
/// `fp_arc` mirrors its `start`, `mid` and `end`, which is the whole arc, because a three-point
/// arc states no winding and no angle of its own — the only fields this grammar gives it are
/// those three points, a stroke and a layer, so reflecting the points reflects the arc exactly
/// and the legacy centre-and-`(angle ...)` spelling is refused by name instead; `fp_poly`
/// mirrors every vertex; and `fp_text` mirrors its anchor, negates its angle and takes the
/// `(justify mirror)` marker of the face it lands on.
///
/// A construct this codec keeps but cannot transform makes the flip a refusal naming it and
/// where it sits, exactly as the codec refuses elsewhere: its geometry would otherwise stay on
/// the face the placement just left. `(zone ...)` and `(group ...)` reach objects outside the
/// footprint, which this codec keeps without interpreting, so both are refused by name.
///
/// `(model ...)` is **carried through unchanged**, because that is what the tool that owns this
/// format does. In KiCad 10.0.0 (`pcbnew/footprint.cpp`) `FOOTPRINT::Flip` transforms the
/// position, the layer, the orientation, the fields, the pads, the zones, the drawings and the
/// points, and never reads `Models()`; neither does `FOOTPRINT::Move` or `FOOTPRINT::Rotate`.
/// The one member function that adjusts a model offset is `FOOTPRINT::MoveAnchorPosition`, and
/// it does so precisely because moving the anchor redefines the frame the offset is measured
/// in. A model's offset and turn are therefore stated once, relative to the footprint's own
/// anchor, and the face is applied by whatever renders the board rather than written into the
/// file. Rewriting them on a flip would make this codec disagree with KiCad on a field KiCad
/// deliberately leaves alone.
fn flip(source: &Source, node: usize, side: Side, by: i32) -> Result<Vec<Rewrite>> {
    let at = |index: usize| source.where_is(index);
    let to_back = side == Side::Back;
    let mut ops = Vec::new();
    for child in source.children(node) {
        let Some(head) = source.node(child).and_then(Node::head) else {
            continue;
        };
        match head {
            // The anchor is written by the move itself, which carries the negated angle.
            "at" => {}
            "layer" => {
                ops.push(inline(
                    source,
                    child,
                    Node::list("layer", vec![Node::Atom(Atom::string(side.layer()))]),
                    "layer",
                )?);
            }
            "property" | "fp_text" | "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" => {
                ops.extend(flip_graphic(source, child, head, to_back, by)?)
            }
            "pad" => ops.extend(flip_pad(source, child, by)?),
            // Stated relative to the footprint's own anchor, which a flip does not move, and
            // left alone by KiCad's own flip. See the contract above.
            "model" => {}
            "zone" | "group" => {
                return Err(format!(
                    "{}: ({head} ...) reaches objects outside this footprint, which this codec keeps without interpreting, so flipping the placement cannot carry it to the other face",
                    at(child)
                ));
            }
            other if FLIP_NEUTRAL.contains(&other) => {}
            other => {
                return Err(format!(
                    "{}: flipping this placement would leave ({other} ...) on the face it left, and this codec keeps that construct without interpreting it",
                    at(child)
                ));
            }
        }
    }
    Ok(ops)
}

/// The rewrites that mirror one footprint graphic, one footprint property or one pad primitive:
/// every local point changes the sign of its y, an `(at ...)` angle is negated with it, a
/// `(layer ...)` becomes the one facing the other way and a text takes or drops its
/// `(justify mirror)`. A pad primitive states no layer, so it simply has none to map.
fn flip_graphic(
    source: &Source,
    item: usize,
    head: &str,
    to_back: bool,
    by: i32,
) -> Result<Vec<Rewrite>> {
    let at = |index: usize| source.where_is(index);
    let mut ops = Vec::new();
    for child in source.children(item) {
        let Some(field) = source.node(child).and_then(Node::head) else {
            continue;
        };
        match field {
            "at" => ops.push(inline(
                source,
                child,
                mirrored_at(source, child, &at(child), by)?,
                "at",
            )?),
            "start" | "mid" | "end" | "center" => ops.push(inline(
                source,
                child,
                mirrored_xy(source, child, &at(child))?,
                field,
            )?),
            "pts" => {
                for vertex in source.children(child) {
                    let Some(kind) = source.node(vertex).and_then(Node::head) else {
                        continue;
                    };
                    if kind != "xy" {
                        return Err(format!(
                            "{}: ({head} ...) states a ({kind} ...) vertex, which this codec keeps without interpreting it, so it cannot be mirrored onto the other face",
                            at(vertex)
                        ));
                    }
                    ops.push(inline(
                        source,
                        vertex,
                        mirrored_xy(source, vertex, &at(vertex))?,
                        "xy",
                    )?);
                }
            }
            "layer" => ops.push(inline(
                source,
                child,
                mirrored_layer(source, child, &at(child))?,
                "layer",
            )?),
            // The marker inside the effects is decided below, with the destination face.
            "effects" => {}
            other if GRAPHIC_NEUTRAL.contains(&other) => {}
            other => {
                return Err(format!(
                    "{}: ({head} ...) carries ({other} ...), whose geometry this codec keeps without interpreting it, so it cannot be mirrored onto the other face",
                    at(child)
                ));
            }
        }
    }
    if matches!(head, "property" | "fp_text") {
        ops.extend(flip_text(source, item, to_back)?);
    }
    Ok(ops)
}

/// The two chamfered corners a mirror about the pad's x axis exchanges, and nothing else: the
/// left and right halves of the pad are untouched by a flip about the board plane.
const CHAMFER_PAIRS: &[(&str, &str)] =
    &[("top_left", "bottom_left"), ("top_right", "bottom_right")];

/// The name of the corner `corner` becomes under a mirror about the pad's x axis.
fn mirrored_corner(corner: &str) -> Option<&'static str> {
    CHAMFER_PAIRS.iter().find_map(|(top, bottom)| {
        if corner == *top {
            Some(*bottom)
        } else if corner == *bottom {
            Some(*top)
        } else {
            None
        }
    })
}

/// The rewrites that mirror one pad: its centre's y and its own angle change sign, its layer
/// set becomes the facing one, and its drill offset follows the mirror. The hole itself is
/// unchanged: it passes through the board and is the same hole from either face.
///
/// A custom pad's `(primitives ...)` are local geometry in the pad's own frame, so each one
/// takes the same mirror as a footprint graphic; a trapezoid's `(rect_delta x y)` is a local
/// difference, so its y changes sign; and a `(chamfer ...)` names corners, so a mirror about
/// the pad's x axis exchanges its top and bottom names.
fn flip_pad(source: &Source, pad: usize, by: i32) -> Result<Vec<Rewrite>> {
    let at = |index: usize| source.where_is(index);
    let node = source
        .node(pad)
        .ok_or_else(|| format!("{}: lost pad", source.file()))?;
    let number = node.text(1).unwrap_or_default().to_string();
    let mut ops = Vec::new();
    for child in source.children(pad) {
        let Some(head) = source.node(child).and_then(Node::head) else {
            continue;
        };
        match head {
            "at" => ops.push(inline(
                source,
                child,
                mirrored_at(source, child, &at(child), by)?,
                "at",
            )?),
            "rect_delta" => ops.push(inline(
                source,
                child,
                mirrored_xy(source, child, &at(child))?,
                "rect_delta",
            )?),
            "chamfer" => {
                let items = source
                    .node(child)
                    .map(Node::items)
                    .ok_or_else(|| format!("{}: lost (chamfer ...)", at(child)))?;
                let mut corners = Vec::new();
                for item in items.iter().skip(1) {
                    let Node::Atom(atom) = item else {
                        return Err(format!(
                            "{}: pad {number:?} states a chamfer corner this codec does not read",
                            at(child)
                        ));
                    };
                    let facing = mirrored_corner(atom.text()).ok_or_else(|| {
                        format!(
                            "{}: pad {number:?} chamfers {:?}, which is not one of the four corner names a mirror can exchange",
                            at(child),
                            atom.text()
                        )
                    })?;
                    corners.push(Node::Atom(Atom::symbol(facing)));
                }
                if corners.is_empty() {
                    return Err(format!(
                        "{}: pad {number:?} states (chamfer) with no corner",
                        at(child)
                    ));
                }
                ops.push(inline(
                    source,
                    child,
                    Node::list("chamfer", corners),
                    "chamfer",
                )?);
            }
            "primitives" => {
                for primitive in source.children(child) {
                    let Some(kind) = source.node(primitive).and_then(Node::head) else {
                        continue;
                    };
                    if !kind.starts_with("gr_") {
                        return Err(format!(
                            "{}: pad {number:?} builds its outline from ({kind} ...), which this codec keeps without interpreting it, so it cannot be mirrored onto the other face",
                            at(primitive)
                        ));
                    }
                    ops.extend(flip_graphic(source, primitive, kind, false, 0)?);
                }
            }
            "layers" => {
                let names: Vec<Node> = source
                    .node(child)
                    .map(Node::items)
                    .unwrap_or_default()
                    .iter()
                    .skip(1)
                    .filter_map(|i| match i {
                        Node::Atom(a) => Some(Node::Atom(Atom::string(opposite_layer(a.text())))),
                        Node::List(_) => None,
                    })
                    .collect();
                if names.is_empty() {
                    return Err(format!("{}: pad {number:?} has no layer set", at(child)));
                }
                ops.push(inline(
                    source,
                    child,
                    Node::list("layers", names),
                    "layers",
                )?);
            }
            "drill" => {
                if let Some(offset) = source.child_named(child, "offset") {
                    ops.push(inline(
                        source,
                        offset,
                        mirrored_xy(source, offset, &at(offset))?,
                        "offset",
                    )?);
                }
            }
            other if PAD_NEUTRAL.contains(&other) => {}
            other => {
                return Err(format!(
                    "{}: pad {number:?} carries ({other} ...), whose geometry this codec keeps without interpreting it, so it cannot be mirrored onto the other face",
                    at(child)
                ));
            }
        }
    }
    Ok(ops)
}

fn side_prefix(side: Side) -> &'static str {
    match side {
        Side::Front => "F",
        Side::Back => "B",
    }
}

/// The source a file the change set creates starts from. Only a creating change may name a file
/// the project does not carry, and every edit of that file must agree on what it is: symbols
/// added to a new library, one footprint as its own file, or the `Ailuros` nickname in a new
/// table.
fn created(name: &str, group: &[&Edit]) -> Result<Source> {
    let refuse = |why: &str| format!("{name}: the change set names a file that is not open; {why}");
    let stem = name.rsplit('/').next().unwrap_or(name);
    let Some(first) = group.first() else {
        return Err(refuse("nothing would create it"));
    };
    match &first.change {
        Change::AddLibrarySymbol { .. } | Change::CopyLibrarySymbol { .. } => {
            if !name.ends_with(".kicad_sym")
                || !group.iter().all(|e| {
                    matches!(
                        e.change,
                        Change::AddLibrarySymbol { .. } | Change::CopyLibrarySymbol { .. }
                    )
                })
            {
                return Err(refuse("only symbols may create a .kicad_sym library"));
            }
            Ok(SymbolLibrary::blank(name)?.source().clone())
        }
        Change::AddLibraryFootprint { text } => {
            if group.len() != 1 || !name.ends_with(".kicad_mod") {
                return Err(refuse("one footprint creates one .kicad_mod and nothing else"));
            }
            let file = FootprintFile::parse(name, text.as_bytes())?;
            let wanted = stem.trim_end_matches(".kicad_mod");
            if file.footprint().name != wanted {
                return Err(format!(
                    "{name}: the footprint is named {:?}, and KiCad finds a library footprint by its \
                     file name {wanted:?}",
                    file.footprint().name
                ));
            }
            if !file.writable() {
                return Err(format!(
                    "{name}: the authored footprint declares a version newer than this codec"
                ));
            }
            Ok(file.source().clone())
        }
        Change::RegisterLibrary { kind } => {
            if stem != kind.file() || !group.iter().all(|e| e.change == first.change) {
                let why = format!(
                    "only the {} nickname may create {}",
                    LibraryEntry::ailuros(*kind).name,
                    kind.file()
                );
                return Err(refuse(why.as_str()));
            }
            Source::parse(name, LibraryTable::blank(*kind).bytes())
        }
        _ => Err(refuse("only a library, a footprint or a library table is created")),
    }
}

fn fresh(source: &Source, uuid: &str, construct: &str) -> Result<()> {
    if !is_uuid(uuid) {
        return Err(format!(
            "{}: a new {construct} needs a fresh UUID, not {uuid:?}",
            source.file()
        ));
    }
    if (0..source.len()).any(|index| source.uuid(index) == Some(uuid)) {
        return Err(format!(
            "{}: identity {uuid} is already used; a new {construct} needs a fresh one",
            source.file()
        ));
    }
    Ok(())
}

/// `node` with every `(uuid ...)` inside it replaced by the next identity `minted` gives.
fn renewed(node: &Node, minted: &mut Identities) -> Node {
    match node {
        Node::Atom(_) => node.clone(),
        Node::List(_) if node.head() == Some("uuid") => {
            Node::list("uuid", vec![Node::Atom(Atom::string(minted.next()))])
        }
        Node::List(parts) => Node::List(parts.iter().map(|p| renewed(p, minted)).collect()),
    }
}

/// `item` with its own `(at x y φ)` turned `by` further. Inside a board a pad's and a text's angle
/// is their angle on the board, which includes the placement's, while a graphic's points stay in
/// the footprint's unturned frame (see [`crate::kicad::layout`]). A trailing `unlocked` stays.
fn turned(item: Node, by: i32, whence: &str) -> Result<Node> {
    let mut parts = match item {
        Node::List(parts) if by != 0 => parts,
        other => return Ok(other),
    };
    if let Some(at) = parts.iter_mut().find(|p| p.head() == Some("at")) {
        let existing = match at.text(3) {
            Some("unlocked") | None => None,
            Some(text) => Some(deg_to_mdeg(text, whence)?),
        };
        let angle = Node::Atom(Atom::number(mdeg_to_deg(
            (existing.unwrap_or(0) + by).rem_euclid(360_000),
        )));
        if let Node::List(fields) = at
            && fields.len() >= 3
        {
            if existing.is_some() {
                fields[3] = angle;
            } else {
                fields.insert(3, angle);
            }
        }
    }
    Ok(Node::List(parts))
}

/// The board form of a library footprint, for [`Change::PlaceLibraryFootprint`]: the library's
/// own items in their own order behind the placement's name, face, identity and anchor, with the
/// `Reference` and `Value` texts, the symbol path after the last property and each named pad's
/// net. What a library file states about itself (`version`, `generator`, `tedit`) and what the
/// placement states anew (`layer`, `uuid`, `at`, `path`) are not copied. Built on the front and
/// flipped onto the back by [`flip`] on a one-line scratch copy, so both faces come from one
/// mirror.
fn library_placement(board: &Source, change: &Change) -> Result<Node> {
    let Change::PlaceLibraryFootprint {
        text,
        lib_id,
        uuid,
        at,
        rotation_mdeg,
        side,
        path,
        reference,
        value,
        nets,
    } = change
    else {
        return Err(format!(
            "{}: only a library placement is built from a library footprint",
            board.file()
        ));
    };
    let library = FootprintFile::parse(lib_id, text.as_bytes()).map_err(|why| {
        format!(
            "{}: the library footprint {lib_id} does not read: {why}",
            board.file()
        )
    })?;
    let missing: Vec<&String> = nets
        .keys()
        .filter(|number| library.footprint().pad(number).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "{}: {lib_id} has no pad {missing:?} to carry a net",
            board.file()
        ));
    }
    let num = |v: i64| Node::Atom(Atom::number(nm_to_mm(v)));
    let turn = rotation_mdeg.rem_euclid(360_000);
    let mut anchor = vec![num(at[0]), num(at[1])];
    if turn != 0 {
        anchor.push(Node::Atom(Atom::number(mdeg_to_deg(turn))));
    }
    let mut items = vec![
        Node::Atom(Atom::symbol("footprint")),
        Node::Atom(Atom::string(lib_id.clone())),
        Node::list("layer", vec![Node::Atom(Atom::string(Side::Front.layer()))]),
        Node::list("uuid", vec![Node::Atom(Atom::string(uuid.clone()))]),
        Node::list("at", anchor),
    ];
    let mut minted = Identities::seeded(&format!("{uuid}.items"));
    let mut named = BTreeSet::new();
    // Built on the front and mirrored after, so a back placement's angle enters negated.
    let by = if *side == Side::Front { turn } else { -turn };
    let whence = format!("{}: {lib_id}", board.file());
    for item in library.source().root().items().iter().skip(2) {
        match item.head() {
            Some("version" | "generator" | "generator_version" | "tedit" | "layer" | "uuid"
            | "at" | "path") => {}
            Some("property") => {
                let key = item.text(1).unwrap_or_default().to_owned();
                let mut copy = turned(renewed(item, &mut minted), by, &whence)?;
                let text = match key.as_str() {
                    "Reference" => Some(reference),
                    "Value" => Some(value),
                    _ => None,
                };
                if let (Some(text), Node::List(parts)) = (text, &mut copy)
                    && parts.len() > 2
                {
                    parts[2] = Node::Atom(Atom::string(text.clone()));
                    named.insert(key);
                }
                items.push(copy);
            }
            Some("pad") => {
                let number = item.text(1).unwrap_or_default().to_owned();
                let mut copy = turned(renewed(item, &mut minted), by, &whence)?;
                if let Node::List(parts) = &mut copy {
                    parts.retain(|p| p.head() != Some("net"));
                    // Library pads can omit an identity. A placed land always
                    // needs its own, including each land of a stacked pin.
                    if !parts.iter().any(|p| p.head() == Some("uuid")) {
                        parts.push(Node::list("uuid", vec![Node::Atom(Atom::string(minted.next()))]));
                    }
                    if let Some(net) = nets.get(&number) {
                        let before = parts
                            .iter()
                            .position(|p| p.head() == Some("uuid"))
                            .unwrap_or(parts.len());
                        parts.insert(
                            before,
                            Node::list("net", vec![Node::Atom(Atom::string(net.clone()))]),
                        );
                    }
                }
                items.push(copy);
            }
            Some("fp_text") => items.push(turned(renewed(item, &mut minted), by, &whence)?),
            _ => items.push(renewed(item, &mut minted)),
        }
    }
    // A library footprint without one of the two texts still names its placement.
    for (key, text, layer) in [
        ("Reference", reference, "F.SilkS"),
        ("Value", value, "F.Fab"),
    ] {
        if !named.contains(key) {
            items.insert(5, placement_property(key, text, layer, false));
        }
    }
    if let Some(path) = path {
        let after = items
            .iter()
            .rposition(|i| i.head() == Some("property"))
            .map_or(5, |k| k + 1);
        items.insert(
            after,
            Node::list("path", vec![Node::Atom(Atom::string(path.clone()))]),
        );
    }
    let front = Node::List(items);
    if *side == Side::Front {
        return Ok(front);
    }
    let mut scratch = Source::parse(board.file(), write(&front).as_bytes())?;
    let ops = flip(&scratch, 0, Side::Back, 0)
        .map_err(|why| format!("{lib_id} cannot be placed on the back: {why}"))?;
    scratch.rewrite(&ops)?;
    Ok(scratch.root().clone())
}

/// Check one reopened file against the edit that produced it.
fn verify(
    source: &Source,
    edit: &Edit,
    compared: &mut Comparison,
    mismatches: &mut Vec<String>,
) -> Result<()> {
    let key = format!("{} {}", edit.file, edit.target.describe());
    let note = |mismatches: &mut Vec<String>, what: String| mismatches.push(what);
    match &edit.change {
        Change::Hierarchy(page)=>{
            if source.bytes()!=page.bytes(){return Err(format!("{} changed in the sheet rewrite",source.file()))}
        }
        Change::Refit{lib_id,..}=>{
            if locate(source,&edit.target)?.and_then(|i|source.node(i)).and_then(|n|n.text(1))!=Some(lib_id.as_str()){
                note(mismatches,format!("{key} lost its replacement land pattern"))
            }
        }
        Change::Substitute{lib_id,footprint,record,order,..}=>{
            let Some(node)=locate(source,&edit.target)?.and_then(|i|source.node(i)) else{return Err(format!("{key} lost the symbol instance"))};
            if node.child("lib_id").and_then(|n|n.text(1))!=Some(lib_id.as_str()){
                note(mismatches,format!("{key} lost the replacement symbol"))
            }
            for (field,value) in [("Footprint",footprint),("Ailuros Record",record),("Ailuros Order",order)]{
                if !node.children("property").any(|p|p.text(1)==Some(field)&&p.text(2)==Some(value.as_str())){
                    note(mismatches,format!("{key} lost {field}"))
                }
            }
        }
        Change::SetProperty { value } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: property missing after reopen"));
                return Ok(());
            };
            let found = source
                .node(index)
                .and_then(|n| n.text(2))
                .unwrap_or_default();
            if found != value.as_str() {
                note(
                    mismatches,
                    format!("{key}: value is {found:?} after reopen, not {value:?}"),
                );
            }
        }
        Change::MovePlacement { to, rotation_mdeg }
        | Change::MoveFootprint {
            to, rotation_mdeg, ..
        } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: placement missing after reopen"));
                return Ok(());
            };
            let (found, angle) = crate::kicad::symbol::read_at(source, index)?;
            compared.coordinates.insert(key.clone(), found);
            compared.orientations.insert(key.clone(), angle);
            if found != *to {
                note(
                    mismatches,
                    format!(
                        "{key}: anchor is ({}, {}) after reopen, not ({}, {})",
                        nm_to_mm(found[0]),
                        nm_to_mm(found[1]),
                        nm_to_mm(to[0]),
                        nm_to_mm(to[1])
                    ),
                );
            }
            if angle != *rotation_mdeg {
                note(
                    mismatches,
                    format!(
                        "{key}: orientation is {} after reopen, not {}",
                        mdeg_to_deg(angle),
                        mdeg_to_deg(*rotation_mdeg)
                    ),
                );
            }
            if let Change::MoveFootprint { side, .. } = &edit.change {
                let layer = source
                    .child_named(index, "layer")
                    .and_then(|i| source.node(i))
                    .and_then(|n| n.text(1))
                    .unwrap_or_default()
                    .to_string();
                compared
                    .layers
                    .insert(format!("{key} layer"), vec![layer.clone()]);
                if layer != side.layer() {
                    note(
                        mismatches,
                        format!(
                            "{key}: layer is {layer:?} after reopen, not {:?}",
                            side.layer()
                        ),
                    );
                }
            }
        }
        Change::RenameReference { reference } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: symbol missing after reopen"));
                return Ok(());
            };
            let property = source
                .children_named(index, "property")
                .into_iter()
                .filter_map(|p| source.node(p))
                .find(|p| p.text(1) == Some("Reference"))
                .and_then(|p| p.text(2))
                .unwrap_or_default();
            if property != reference.as_str() {
                note(
                    mismatches,
                    format!("{key}: Reference reads {property:?} after reopen, not {reference:?}"),
                );
            }
            for named in reference_nodes(source, index) {
                let found = source
                    .node(named)
                    .and_then(|n| n.text(1))
                    .unwrap_or_default();
                if found != reference.as_str() {
                    note(
                        mismatches,
                        format!(
                            "{key}: an instance at {} still names {found:?} after reopen, not \
                             {reference:?}",
                            source.where_is(named)
                        ),
                    );
                }
            }
        }
        Change::RenameLabel { text } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: label missing after reopen"));
                return Ok(());
            };
            let found = source
                .node(index)
                .and_then(|n| n.text(1))
                .unwrap_or_default();
            if found != text.as_str() {
                note(
                    mismatches,
                    format!("{key}: label reads {found:?} after reopen, not {text:?}"),
                );
            }
        }
        Change::SetPadNet { net } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: pad missing after reopen"));
                return Ok(());
            };
            let found = source
                .child_named(index, "net")
                .and_then(|i| source.node(i))
                .and_then(|n| n.text(1))
                .unwrap_or_default()
                .to_string();
            if found != *net {
                note(
                    mismatches,
                    format!("{key}: pad net is {found:?} after reopen, not {net:?}"),
                );
            }
        }
        Change::AddLibrarySymbol { draft, uuid } => {
            let library = SymbolLibrary::parse(source.file(), source.bytes())?;
            let Some(symbol) = library.symbol(&draft.name) else {
                note(
                    mismatches,
                    format!("{key}: symbol {:?} is missing after reopen", draft.name),
                );
                return Ok(());
            };
            if symbol.uuid.as_deref() != Some(uuid.as_str()) {
                note(
                    mismatches,
                    format!("{key}: symbol {:?} lost its identity on reopen", draft.name),
                );
            }
            // Pins in file order, which is unit by unit, each with its unit, its stacking flag
            // and its alternates.
            type Read<'a> = (u32, &'a str, &'a str, &'a str, Point, i32, i64, bool, Vec<String>);
            let found: Vec<Read<'_>> = symbol
                .pins
                .iter()
                .map(|p| {
                    (
                        p.unit,
                        p.number.as_str(),
                        p.name.as_str(),
                        p.electrical.name(),
                        p.at,
                        p.orientation_mdeg,
                        p.length,
                        p.hidden,
                        p.alternates
                            .iter()
                            .map(|(n, k)| format!("{n} {}", k.name()))
                            .collect(),
                    )
                })
                .collect();
            let mut wanted: Vec<Read<'_>> = draft
                .pins
                .iter()
                .map(|p| {
                    (
                        u32::from(p.unit.max(1)),
                        p.number.as_str(),
                        p.name.as_str(),
                        p.electrical.name(),
                        p.at,
                        p.orientation_mdeg.rem_euclid(360_000),
                        p.length,
                        p.hidden,
                        p.alternates
                            .iter()
                            .map(|(n, k)| format!("{n} {}", k.name()))
                            .collect(),
                    )
                })
                .collect();
            wanted.sort_by_key(|pin| pin.0);
            if found != wanted {
                note(
                    mismatches,
                    format!("{key}: the pins of {:?} differ after reopen", draft.name),
                );
            }
            for property in &draft.properties {
                let read = symbol.property(&property.key);
                if read.map(|p| (p.value.as_str(), p.hidden))
                    != Some((property.value.as_str(), property.hidden))
                {
                    note(
                        mismatches,
                        format!(
                            "{key}: property {:?} of {:?} differs after reopen",
                            property.key, draft.name
                        ),
                    );
                }
            }
        }
        Change::CopyLibrarySymbol {
            definition,
            name,
            footprint,
        } => {
            let library = SymbolLibrary::parse(source.file(), source.bytes())?;
            let Some(symbol) = library.symbols().iter().find(|s| s.name == *name) else {
                note(
                    mismatches,
                    format!("{key}: symbol {name:?} is missing after reopen"),
                );
                return Ok(());
            };
            if symbol.property("Footprint").map(|p| p.value.as_str()) != Some(footprint.as_str()) {
                note(
                    mismatches,
                    format!("{key}: symbol {name:?} does not name {footprint:?} after reopen"),
                );
            }
            // The copy keeps every pin of the definition it was made from.
            fn pins(node: &Node) -> usize {
                usize::from(node.head() == Some("pin"))
                    + node.items().iter().map(pins).sum::<usize>()
            }
            let wanted = Source::parse("copied symbol", definition.as_bytes())
                .map(|s| pins(s.root()))?;
            if symbol.pins.len() != wanted {
                note(
                    mismatches,
                    format!("{key}: the pins of {name:?} differ after reopen"),
                );
            }
        }
        Change::ReplaceLibrarySymbol {
            definition,
            name,
            footprint,
            ..
        } => {
            let wanted = copied_definition(definition, name, footprint).map(|n| write(&n))?;
            let held = source
                .children_named(0, "symbol")
                .into_iter()
                .filter_map(|index| source.node(index))
                .find(|node| node.text(1) == Some(name.as_str()))
                .map(write);
            if held.as_deref() != Some(wanted.as_str()) {
                note(
                    mismatches,
                    format!("{key}: symbol {name:?} is not the newer release after reopen"),
                );
            }
        }
        Change::ReplaceLibraryFootprint { text, .. } => {
            let wanted = Source::parse(source.file(), text.as_bytes()).map(|s| write(s.root()))?;
            if write(source.root()) != wanted {
                note(
                    mismatches,
                    format!("{key}: the footprint is not the newer release after reopen"),
                );
            }
        }
        Change::AddLibraryFootprint { text } => {
            if source.bytes() != text.as_bytes() {
                note(
                    mismatches,
                    format!("{key}: the footprint's bytes differ from the authored text"),
                );
            }
        }
        Change::RegisterLibrary { kind } => {
            let table = LibraryTable::parse(source.file(), source.bytes())?;
            let entry = LibraryEntry::ailuros(*kind);
            if table.kind() != *kind
                || table.entry(&entry.name).map(|e| e.uri.as_str()) != Some(entry.uri.as_str())
            {
                note(
                    mismatches,
                    format!(
                        "{key}: {} does not resolve {} to {} after reopen",
                        kind.file(),
                        entry.name,
                        entry.uri
                    ),
                );
            }
        }
        Change::MoveVia { to } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: via missing after reopen"));
                return Ok(());
            };
            let (found, _) = crate::kicad::symbol::read_at(source, index)?;
            if found != *to {
                note(mismatches, format!("{key}: via centre differs after reopen"));
            }
        }
        Change::SetLocked { locked } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: item missing after reopen"));
                return Ok(());
            };
            if crate::kicad::board::is_locked(source, index) != *locked {
                note(
                    mismatches,
                    format!(
                        "{key}: {} after reopen",
                        if *locked { "not locked" } else { "still locked" }
                    ),
                );
            }
        }
        Change::AddZone { zone, uuid } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let board = BoardFile::parse(source.file(), source.bytes())?;
                let found = board
                    .zones()
                    .iter()
                    .find(|z| z.node == index)
                    .ok_or_else(|| format!("{key}: the zone does not read as one after reopen"))?;
                if found.outline != zone.outline
                    || found.layers != zone.layers
                    || found.keepout != zone.keepout
                    || found.settings != zone.settings
                    || found.polygons != zone.fills
                {
                    return Err(format!("{key}: the zone reads differently after reopen"));
                }
                Ok(())
            })?;
        }
        Change::SetZoneFill { fills } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: zone missing after reopen"));
                return Ok(());
            };
            let board = BoardFile::parse(source.file(), source.bytes())?;
            if board
                .zones()
                .iter()
                .find(|z| z.node == index)
                .is_none_or(|z| z.polygons != *fills)
            {
                note(mismatches, format!("{key}: the fill differs after reopen"));
            }
        }
        Change::MoveSegment { start, end } => {
            let Ok(Some(index)) = locate(source, &edit.target) else {
                note(mismatches, format!("{key}: segment missing after reopen"));
                return Ok(());
            };
            let found_start = crate::kicad::symbol::read_xy(source, index, "start")?;
            let found_end = crate::kicad::symbol::read_xy(source, index, "end")?;
            if found_start != *start || found_end != *end {
                note(
                    mismatches,
                    format!("{key}: segment endpoints differ after reopen"),
                );
            }
        }
        Change::RemoveWire
        | Change::RemoveJunction
        | Change::RemoveSegment
        | Change::RemoveVia
        | Change::RemoveGraphic
        | Change::RemoveFootprint
        | Change::RemoveSymbol
        | Change::RemoveZone
        | Change::RemoveLabel => {
            if let Some(uuid) = edit.target.uuid()
                && (0..source.len()).any(|index| source.uuid(index) == Some(uuid))
            {
                note(
                    mismatches,
                    format!("{key}: still present after reopen, though removal was staged"),
                );
            }
        }
        Change::AddSymbol {
            lib_id,
            footprint,
            reference,
            value,
            at: anchor,
            rotation_mdeg,
            uuid,
            ..
        } => {
            compared.coordinates.insert(key.clone(), *anchor);
            compared.orientations.insert(key.clone(), *rotation_mdeg);
            check_added(source, uuid, &key, mismatches, |index| {
                let (found, angle) = crate::kicad::symbol::read_at(source, index)?;
                let found_lib = source
                    .child_named(index, "lib_id")
                    .and_then(|i| source.node(i))
                    .and_then(|n| n.text(1))
                    .unwrap_or_default();
                let property = |name: &str| {
                    source.children_named(index, "property").into_iter().find_map(|i| {
                        let node = source.node(i)?;
                        (node.text(1) == Some(name)).then(|| node.text(2))?
                    })
                };
                let found_reference = property("Reference").unwrap_or_default();
                if property("Value") != Some(value.as_str()) {
                    return Err(format!("{key}: value differs after reopen"));
                }
                if let Some(package) = footprint
                    && property("Footprint") != Some(package.as_str())
                {
                    return Err(format!("{key}: selected footprint differs after reopen"));
                }
                if found != *anchor || angle != rotation_mdeg.rem_euclid(360_000) {
                    return Err(format!("{key}: symbol pose differs after reopen"));
                }
                if found_lib != lib_id.as_str() {
                    return Err(format!(
                        "{key}: lib_id is {found_lib:?} after reopen, not {lib_id:?}"
                    ));
                }
                if found_reference != reference.as_str() {
                    return Err(format!(
                        "{key}: reference is {found_reference:?} after reopen, not {reference:?}"
                    ));
                }
                Ok(())
            })?;
        }
        Change::AddLabel {
            kind,
            text,
            at: anchor,
            rotation_mdeg,
            uuid,
        } => {
            compared.coordinates.insert(key.clone(), *anchor);
            compared.orientations.insert(key.clone(), *rotation_mdeg);
            check_added(source, uuid, &key, mismatches, |index| {
                let node = source
                    .node(index)
                    .ok_or_else(|| format!("{key}: label lost after reopen"))?;
                let (found, angle) = crate::kicad::symbol::read_at(source, index)?;
                if node.head() != Some(kind.head()) {
                    return Err(format!(
                        "{key}: label reopened as {:?}, not {:?}",
                        node.head().unwrap_or_default(),
                        kind.head()
                    ));
                }
                if node.text(1) != Some(text.as_str()) {
                    return Err(format!(
                        "{key}: label reads {:?} after reopen, not {text:?}",
                        node.text(1).unwrap_or_default()
                    ));
                }
                if found != *anchor || angle != rotation_mdeg.rem_euclid(360_000) {
                    return Err(format!("{key}: label anchor differs after reopen"));
                }
                Ok(())
            })?;
        }
        Change::AddWire { from, to, uuid } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let pts = crate::kicad::symbol::read_pts(source, index)?;
                if pts.len() != 2 || pts[0] != *from || pts[1] != *to {
                    return Err(format!("{key}: wire endpoints differ after reopen"));
                }
                Ok(())
            })?;
        }
        Change::AddEdgeCut { uuid, .. } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let layer = source
                    .child_named(index, "layer")
                    .and_then(|i| source.node(i))
                    .and_then(|n| n.text(1))
                    .unwrap_or_default();
                if layer != "Edge.Cuts" {
                    return Err(format!(
                        "{key}: the edge cut is on {layer:?} after reopen, not \"Edge.Cuts\""
                    ));
                }
                Ok(())
            })?;
        }
        Change::AddJunction { at: point, uuid } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let (found, _) = crate::kicad::symbol::read_at(source, index)?;
                if found != *point {
                    return Err(format!("{key}: junction moved after reopen"));
                }
                Ok(())
            })?;
        }
        Change::AddSegment {
            start,
            end,
            width,
            layer,
            uuid,
            ..
        } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let found_start = crate::kicad::symbol::read_xy(source, index, "start")?;
                let found_end = crate::kicad::symbol::read_xy(source, index, "end")?;
                let found_width = crate::kicad::symbol::read_scalar(source, index, "width")?;
                let found_layer = source
                    .child_named(index, "layer")
                    .and_then(|i| source.node(i))
                    .and_then(|n| n.text(1))
                    .unwrap_or_default();
                if found_start != *start || found_end != *end {
                    return Err(format!("{key}: segment endpoints differ after reopen"));
                }
                if found_width != *width {
                    return Err(format!("{key}: segment width differs after reopen"));
                }
                if found_layer != layer.as_str() {
                    return Err(format!(
                        "{key}: segment layer is {found_layer:?} after reopen, not {layer:?}"
                    ));
                }
                Ok(())
            })?;
        }
        Change::AddVia {
            at: point,
            size,
            drill,
            layers,
            uuid,
            ..
        } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let (found, _) = crate::kicad::symbol::read_at(source, index)?;
                let found_size = crate::kicad::symbol::read_scalar(source, index, "size")?;
                let found_drill = crate::kicad::symbol::read_scalar(source, index, "drill")?;
                let names: Vec<String> = source
                    .child_named(index, "layers")
                    .and_then(|i| source.node(i))
                    .map(|n| {
                        n.items()
                            .iter()
                            .skip(1)
                            .filter_map(|item| match item {
                                Node::Atom(atom) => Some(atom.text().to_string()),
                                Node::List(_) => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if found != *point || found_size != *size || found_drill != *drill {
                    return Err(format!("{key}: via geometry differs after reopen"));
                }
                if names != vec![layers.0.clone(), layers.1.clone()] {
                    return Err(format!("{key}: via span differs after reopen"));
                }
                Ok(())
            })?;
        }
        Change::PlaceLibraryFootprint {
            text,
            lib_id,
            uuid,
            at: point,
            rotation_mdeg,
            side,
            reference,
            value,
            nets,
            ..
        } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let (found, angle) = crate::kicad::symbol::read_at(source, index)?;
                if found != *point || angle != rotation_mdeg.rem_euclid(360_000) {
                    return Err(format!("{key}: placement pose differs after reopen"));
                }
                let placed = crate::kicad::footprint::read_footprint(source, index)?;
                if placed.layer != side.layer() {
                    return Err(format!(
                        "{key}: placement side is {:?} after reopen, not {:?}",
                        placed.layer,
                        side.layer()
                    ));
                }
                let library = FootprintFile::parse(lib_id, text.as_bytes())?;
                let library = library.footprint();
                if placed.pads.len() != library.pads.len()
                    || placed.graphics.len() != library.graphics.len()
                    || placed.properties.len() < library.properties.len()
                {
                    return Err(format!(
                        "{key}: the placement holds {} pad(s), {} graphic item(s) and {} property(ies) after reopen, where the library footprint holds {}, {} and {}",
                        placed.pads.len(),
                        placed.graphics.len(),
                        placed.properties.len(),
                        library.pads.len(),
                        library.graphics.len(),
                        library.properties.len()
                    ));
                }
                if placed.property("Reference") != Some(reference.as_str())
                    || placed.property("Value") != Some(value.as_str())
                {
                    return Err(format!(
                        "{key}: the placement reads {:?} {:?} after reopen, not {reference:?} {value:?}",
                        placed.property("Reference"),
                        placed.property("Value")
                    ));
                }
                for (number, net) in nets {
                    let written = source
                        .children_named(index, "pad")
                        .into_iter()
                        .find(|&pad| {
                            source.node(pad).and_then(|n| n.text(1)) == Some(number.as_str())
                        })
                        .and_then(|pad| source.child_named(pad, "net"))
                        .and_then(|n| source.node(n))
                        .and_then(|n| n.text(1));
                    if written != Some(net.as_str()) {
                        return Err(format!(
                            "{key}: pad {number} is on {written:?} after reopen, not {net:?}"
                        ));
                    }
                }
                Ok(())
            })?;
        }
        Change::AddFootprint {
            uuid,
            at: point,
            rotation_mdeg,
            side,
            ..
        } => {
            check_added(source, uuid, &key, mismatches, |index| {
                let (found, angle) = crate::kicad::symbol::read_at(source, index)?;
                let layer = source
                    .child_named(index, "layer")
                    .and_then(|i| source.node(i))
                    .and_then(|n| n.text(1))
                    .unwrap_or_default();
                if found != *point || angle != *rotation_mdeg {
                    return Err(format!("{key}: placement pose differs after reopen"));
                }
                if layer != side.layer() {
                    return Err(format!(
                        "{key}: placement side is {layer:?} after reopen, not {:?}",
                        side.layer()
                    ));
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}

fn check_added(
    source: &Source,
    uuid: &str,
    key: &str,
    mismatches: &mut Vec<String>,
    check: impl FnOnce(usize) -> Result<()>,
) -> Result<()> {
    match (0..source.len()).find(|index| source.uuid(*index) == Some(uuid)) {
        Some(index) => {
            if let Err(why) = check(index) {
                mismatches.push(why);
            }
        }
        None => mismatches.push(format!("{key}: {uuid} is absent after reopen")),
    }
    Ok(())
}
