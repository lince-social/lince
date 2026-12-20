//! Shared physical input to assembly, electrical studies and release.
//! Positions on the source board remain integer nm. Each derived frame is
//! evaluated from the original geometry, including mirrored back-side pads.
use super::{
    Side,
    board::{BoardFile, Placement},
    footprint::Pad,
    frame::{self, Frame},
    layout::{self, Layout},
    pour, rotate,
};
use crate::{
    Point, Result,
    routing::{AssemblyFrame, to_assembly},
    rules::stack::Stack,
};

/// The routing and refill policy shared by the physical readers (nm).
pub const POUR_EDGE: i64 = 300_000;

/// Refuse a stale fill even on an imported board that has never been edited here.
pub fn current(board: &BoardFile) -> Result<()> {
    let changed = pour::refill_all(board, POUR_EDGE)
        .map_err(|why| {
            format!(
                "Stale copper on {}. Cannot refill pours. {why}",
                board.source().file()
            )
        })?
        .into_iter()
        .filter(|r| r.changed)
        .map(|r| format!("{} {}", r.net, r.uuid))
        .collect::<Vec<_>>();
    if changed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Stale copper on {} · {} needs refilling. Use Refill pours and recompute.",
            board.source().file(),
            changed.join(", ")
        ))
    }
}
/// One read of an editable board. The file is retained for exact arcs, fills,
/// pad outlines, drill offsets, through and blind spans and stack sublayers.
pub struct Finished<'a> {
    /// Original native geometry, before any change of coordinates.
    pub board: &'a BoardFile,
    /// Closed edge, cutouts, drills, via spans and seating frames.
    pub frame: Frame,
    /// Ordered physical cross-section.
    pub stack: Stack,
    /// Individual dielectric sublayers, without series reduction.
    pub construction: Vec<crate::rules::stack::Ply>,
    /// Whether the board includes its own layer construction.
    pub specified: bool,
    /// Assembly/export origin in source coordinates.
    pub axes: AssemblyFrame,
}
/// A right-handed mating frame. Its z axis points out of the occupied face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attachment {
    /// Nominal footprint origin in assembly nanometres.
    pub at: [i64; 3],
    /// Basis vectors in the assembly frame.
    pub axes: [[f64; 3]; 3],
    /// KiCad positive turns in the y-up frame, millidegrees.
    pub angle: i32,
    /// Occupied face.
    pub side: Side,
}
/// The source position occupied by a land (as distinct from its drilled hole).
pub fn land(placement: &Placement, pad: &Pad) -> Point {
    let [x, y] = placement.pad_at(pad);
    let [dx, dy] = pad
        .drill
        .map(|d| rotate(d.offset, pad.rotation_mdeg))
        .unwrap_or_default();
    [x + dx, y + dy]
}
/// Project a point to the occupied face exactly once.
pub fn position(frame: &AssemblyFrame, p: Point, side: Side) -> [i64; 3] {
    to_assembly(
        frame,
        p,
        match side {
            Side::Front => crate::Side::Top,
            Side::Back => crate::Side::Bottom,
        },
    )
}
/// The attachment frame belongs to the footprint, independent of any individual pad.
pub fn attachment(frame: &AssemblyFrame, p: &Placement) -> Attachment {
    let (s, c) = (f64::from(p.rotation_mdeg) / 1000.).to_radians().sin_cos();
    let up = if p.side == Side::Front { 1. } else { -1. };
    Attachment {
        at: position(frame, p.at, p.side),
        axes: [[c, s, 0.], [-s * up, c * up, 0.], [0., 0., up]],
        angle: p.rotation_mdeg,
        side: p.side,
    }
}
impl<'a> Finished<'a> {
    /// Resolve a finished board in the requested frame. A stale pour never
    /// yields an accepted power or manufacturing input.
    pub fn read(board: &'a BoardFile, origin_nm: Point) -> Result<Self> {
        current(board)?;
        let frame = frame::frame(board)?;
        let specified = board
            .source()
            .root()
            .child("setup")
            .and_then(|s| s.child("stackup"))
            .is_some();
        let (stack, construction) = layout::construction(board)?;
        let axes = AssemblyFrame {
            stack_nm: stack.thickness(),
            origin_nm,
        };
        Ok(Self {
            board,
            frame,
            stack,
            construction,
            specified,
            axes,
        })
    }
    /// A new frame with the same geometry and stack.
    pub fn shifted(&self, origin_nm: Point) -> AssemblyFrame {
        AssemblyFrame {
            origin_nm,
            ..self.axes
        }
    }
    /// The copper used for electrical calculations, with all mechanical
    /// omissions in the layout projection retained in this board's frame.
    pub fn electrical(&self) -> Result<Layout> {
        layout::copper(self.board)
    }
    /// Manufacturing accepts only geometry the selected writer can preserve.
    pub fn fabrication(&self) -> Result<Layout> {
        layout::design(self.board)
    }
    /// Capture a pad centre in the same frame used for its attachment.
    pub fn pad(&self, p: &Placement, pad: &Pad) -> [i64; 3] {
        position(&self.axes, land(p, pad), p.side)
    }
    /// Named source and assembly coordinates for an inspector.
    pub fn summary(&self) -> String {
        format!(
            "{} · {} nm · {} · {} contours · {} holes · {} tracks · {} arcs · {} vias · {} fills · {} poses",
            self.board.source().file(),
            self.axes.stack_nm,
            if self.specified {
                "file stack"
            } else {
                "nominal layer materials"
            },
            1 + self.frame.cutouts.len(),
            self.frame.holes.len(),
            self.board.segments().len(),
            self.board.arcs().len(),
            self.board.vias().len(),
            self.board
                .zones()
                .iter()
                .map(|z| z.polygons.len())
                .sum::<usize>(),
            self.frame.seats.len()
        )
    }
}
