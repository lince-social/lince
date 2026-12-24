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

pub const POUR_EDGE: i64 = 300_000;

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
pub struct Finished<'a> {
    pub board: &'a BoardFile,
    pub frame: Frame,
    pub stack: Stack,
    pub construction: Vec<crate::rules::stack::Ply>,
    pub specified: bool,
    pub axes: AssemblyFrame,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attachment {
    pub at: [i64; 3],
    pub axes: [[f64; 3]; 3],
    pub angle: i32,
    pub side: Side,
}
pub fn land(placement: &Placement, pad: &Pad) -> Point {
    let [x, y] = placement.pad_at(pad);
    let [dx, dy] = pad
        .drill
        .map(|d| rotate(d.offset, pad.rotation_mdeg))
        .unwrap_or_default();
    [x + dx, y + dy]
}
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
    pub fn shifted(&self, origin_nm: Point) -> AssemblyFrame {
        AssemblyFrame {
            origin_nm,
            ..self.axes
        }
    }
    pub fn electrical(&self) -> Result<Layout> {
        layout::copper(self.board)
    }
    pub fn fabrication(&self) -> Result<Layout> {
        layout::design(self.board)
    }
    pub fn pad(&self, p: &Placement, pad: &Pad) -> [i64; 3] {
        position(&self.axes, land(p, pad), p.side)
    }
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
