//! The **accepted board frame**: the outline, the holes and the placements of one `.kicad_pcb`,
//! read once so that the assembly (05), power (12) and manufacturing (19) start from the same
//! numbers instead of each reading `Edge.Cuts` its own way.
//!
//! - **Outline.** Every shape on `Edge.Cuts` — `gr_line`, `gr_arc`, `gr_rect`, `gr_circle`,
//!   `gr_poly` and `gr_curve`, and the `fp_line`, `fp_arc`, `fp_rect`, `fp_circle` and `fp_poly`
//!   a footprint draws there, turned and moved with its placement — is chained end to end into
//!   closed contours. The contour that encloses the most area is the board; every other one is a
//!   cutout and must lie inside it. An end that nothing continues refuses the board at that
//!   point, naming the item, rather than closing it with a guessed side. Ends join within
//!   [`JOIN_TOLERANCE`], which is Lince's own choice. An arc or a circle is the polyline inscribed
//!   in it, [`ARC_SEGMENTS`] chords per arc or circle; a curve is the polyline [`flatten_bezier`]
//!   gives. Text on `Edge.Cuts` draws no outline.
//! - **Holes.** Every drilled pad at its hole centre on the board ([`Placement::pad_at`]), its
//!   slot turned as the pad is on the board, plated for `thru_hole` and unplated for
//!   `np_thru_hole`, with the copper layers it reaches; and every via, with the copper layers it
//!   spans ([`BoardFile::via_span`]). [`Frame::stray`] names a hole whose centre is off the board
//!   or inside a cutout.
//! - **Placements.** Each footprint's reference, library name, anchor, angle at any value, face
//!   and symbol path, as the board stores them.
//!
//! [`crate::kicad::layout::design`] reads its board rectangle from [`outline`], so Board routing,
//! Board rules, the power paths and fabrication work from this same outline.
use crate::kicad::board::{ARC_SEGMENTS, BoardFile, GraphicItem, PadRef, Placement, flatten_bezier};
use crate::kicad::footprint::{DrillHole, FpGraphic, PadKind};
use crate::kicad::{Side, mdeg_to_deg, nm_to_mm, rotate};
use crate::{Point, Result};
use std::f64::consts::TAU;

/// The layer the board outline is drawn on.
pub const EDGE_CUTS: &str = "Edge.Cuts";
/// How far apart, in nanometres along each axis, two ends may be and still join one contour.
pub const JOIN_TOLERANCE: i64 = 1_000;
/// The most `Edge.Cuts` shapes one outline is chained from.
pub const MAX_EDGE_ITEMS: usize = 4096;

/// One closed contour of the outline, its points in drawing order without the closing repeat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contour {
    pub points: Vec<Point>,
    /// The items that draw it, in chaining order: `gr_line <uuid>`, `J1 fp_rect #2`.
    pub items: Vec<String>,
}

impl Contour {
    /// The area it encloses, in square nanometres.
    pub fn area(&self) -> i128 {
        let n = self.points.len();
        let mut twice: i128 = 0;
        for k in 0..n {
            let [x0, y0] = self.points[k];
            let [x1, y1] = self.points[(k + 1) % n];
            twice += i128::from(x0) * i128::from(y1) - i128::from(x1) * i128::from(y0);
        }
        twice.abs() / 2
    }
    /// The lowest and the highest corner of its bounding box.
    pub fn extent(&self) -> [Point; 2] {
        let mut low = [i64::MAX; 2];
        let mut high = [i64::MIN; 2];
        for p in &self.points {
            for k in 0..2 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        [low, high]
    }
    /// Whether `p` lies inside, by the crossings of a ray towards +x. A point on the contour
    /// itself may read either way.
    pub fn contains(&self, p: Point) -> bool {
        let n = self.points.len();
        let mut inside = false;
        for k in 0..n {
            let a = self.points[k];
            let b = self.points[(k + 1) % n];
            if (a[1] > p[1]) != (b[1] > p[1]) {
                // Where the edge crosses the line y = p.y, compared with p.x without dividing.
                let lhs = i128::from(p[0] - a[0]) * i128::from(b[1] - a[1]);
                let rhs = i128::from(p[1] - a[1]) * i128::from(b[0] - a[0]);
                if (b[1] > a[1] && lhs < rhs) || (b[1] < a[1] && lhs > rhs) {
                    inside = !inside;
                }
            }
        }
        inside
    }
}

/// What drilled a hole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HoleOf {
    /// A pad of a placement.
    Pad(PadRef),
    /// A via, by its UUID.
    Via(String),
}

/// One hole through the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardHole {
    pub of: HoleOf,
    /// `J1.2`, `H1 hole` for an unnumbered pad, `via <uuid>`.
    pub name: String,
    /// The hole's centre on the board, nanometres.
    pub at: Point,
    pub hole: DrillHole,
    /// The slot's angle on the board, in `[0, 360_000)` millidegrees; 0 for a via.
    pub rotation_mdeg: i32,
    pub plated: bool,
    /// The copper layers it joins, from the front down; none for an unplated hole.
    pub layers: Vec<String>,
}

/// One placement as the frame shares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat {
    pub uuid: String,
    pub reference: Option<String>,
    /// `Nickname:Name`.
    pub lib_id: String,
    /// The anchor on the board, nanometres.
    pub at: Point,
    /// The stored angle, in `[0, 360_000)` millidegrees.
    pub rotation_mdeg: i32,
    pub side: Side,
    /// The schematic symbol instance it answers to.
    pub path: Option<String>,
}

/// The accepted outline, holes and placements of one board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub outline: Contour,
    pub cutouts: Vec<Contour>,
    pub holes: Vec<BoardHole>,
    pub seats: Vec<Seat>,
}

impl Frame {
    /// Whether `p` is on the board: inside the outline and in no cutout.
    pub fn on_board(&self, p: Point) -> bool {
        self.outline.contains(p) && !self.cutouts.iter().any(|c| c.contains(p))
    }
    /// Inspect a proposed footprint correction on the same board that produced this frame.
    /// The optional measured body polygon is in board nanometres. Check complete lands,
    /// including drill offsets and custom primitives, even if the anchor stayed clear.
    pub fn check_placement(
        &self,
        board: &BoardFile,
        placement: &Placement,
        body: Option<Vec<Point>>,
    ) -> Result<()> {
        use super::board::{Shape, pad_shapes};
        let copper = board.copper_layers();
        let mut pads = Vec::new();
        for pad in &placement.footprint.pads {
            let mut shapes = pad_shapes(board.source(), placement, pad)?;
            if let Some(drill) = pad.drill {
                let centre = placement.pad_at(pad);
                let [w, h] = match drill.hole {
                    DrillHole::Circle(d) => [d, d],
                    DrillHole::Oval(size) => size,
                };
                let r = w.min(h) / 2;
                let [dx, dy] = rotate([w / 2 - r, h / 2 - r], pad.rotation_mdeg);
                shapes.push(Shape::Capsule {
                    a: [centre[0] - dx, centre[1] - dy],
                    b: [centre[0] + dx, centre[1] + dy],
                    radius: r,
                });
            }
            for shape in &shapes {
                let sample = match shape {
                    Shape::Disc { center, .. } => *center,
                    Shape::Capsule { a, .. } => *a,
                    Shape::Polygon { points } => *points.first().ok_or("empty pad contour")?,
                };
                if !self.on_board(sample)
                    || std::iter::once(&self.outline).chain(&self.cutouts).any(|path| {
                        let p = &path.points;
                        (0..p.len()).any(|k| shape.touches(&Shape::Capsule {
                            a: p[k],
                            b: p[(k + 1) % p.len()],
                            radius: 0,
                        }))
                    })
                {
                    return Err(format!("pad {} touches or crosses a board edge or cutout", pad.number));
                }
            }
            pads.push((pad.copper_layers(&copper), shapes));
        }
        let body = body.map(|points| Shape::Polygon { points });
        for area in board.zones() {
            let Some(rule) = area.keepout else { continue };
            let layers = area.copper_layers(&copper);
            let zone = Shape::Polygon { points: area.outline.clone() };
            let on_face = rule.footprints && layers.contains(&placement.layer);
            if (on_face && (zone.touches(&Shape::Disc { center: placement.at, radius: 0 })
                || body.as_ref().is_some_and(|b| zone.touches(b))))
                || pads.iter().any(|(span, shapes)| {
                    (on_face || (rule.pads && span.iter().any(|l| layers.contains(l))))
                        && shapes.iter().any(|s| zone.touches(s))
                })
            {
                return Err(format!("the correction enters keepout {}", area.uuid));
            }
        }
        Ok(())
    }

    /// The holes whose centre is off the board or inside a cutout.
    pub fn stray(&self) -> Vec<&BoardHole> {
        self.holes.iter().filter(|h| !self.on_board(h.at)).collect()
    }
    /// The frame in one line: the outline's size, the holes by kind, each placement with its
    /// face and angle, and any stray hole.
    pub fn text(&self) -> String {
        let [low, high] = self.outline.extent();
        let cutouts = match self.cutouts.len() {
            0 => "no cutout".to_owned(),
            n => format!("{n} cutout(s)"),
        };
        let mut parts = vec![format!(
            "outline {} × {} mm over {} point(s), {cutouts}",
            nm_to_mm(high[0] - low[0]),
            nm_to_mm(high[1] - low[1]),
            self.outline.points.len()
        )];
        let vias = self
            .holes
            .iter()
            .filter(|h| matches!(h.of, HoleOf::Via(_)))
            .count();
        let plated = self.holes.iter().filter(|h| h.plated).count() - vias;
        let unplated = self.holes.iter().filter(|h| !h.plated).count();
        parts.push(format!(
            "{} hole(s): {plated} plated pad hole(s), {unplated} unplated, {vias} via(s)",
            self.holes.len()
        ));
        let mut seats: Vec<String> = self
            .seats
            .iter()
            .map(|s| {
                format!(
                    "{} {} {}°",
                    s.reference.as_deref().unwrap_or(&s.uuid),
                    match s.side {
                        Side::Front => "front",
                        Side::Back => "back",
                    },
                    mdeg_to_deg(s.rotation_mdeg)
                )
            })
            .collect();
        seats.sort();
        parts.push(format!("{} placement(s): {}", seats.len(), seats.join(", ")));
        let stray: Vec<String> = self
            .stray()
            .iter()
            .map(|h| format!("{} at ({}, {}) mm", h.name, nm_to_mm(h.at[0]), nm_to_mm(h.at[1])))
            .collect();
        if !stray.is_empty() {
            parts.push(format!("off the board: {}", stray.join(", ")));
        }
        parts.join(" · ")
    }
}

/// One `Edge.Cuts` shape: its points in drawing order and whether it closes on itself.
struct Piece {
    points: Vec<Point>,
    closed: bool,
    item: String,
}

/// The polyline from `start` through `mid` to `end` along their circle, both ends exact.
fn arc(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let f = |p: Point| (p[0] as f64, p[1] as f64);
    let ((ax, ay), (bx, by), (cx, cy)) = (f(start), f(mid), f(end));
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d.abs() < 1.0 {
        // Collinear within a nanometre: the chord is the arc.
        return vec![start, end];
    }
    let (a2, b2, c2) = (ax * ax + ay * ay, bx * bx + by * by, cx * cx + cy * cy);
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    let r = (ax - ux).hypot(ay - uy);
    let angle = |x: f64, y: f64| (y - uy).atan2(x - ux);
    let from = angle(ax, ay);
    let forward = (angle(cx, cy) - from).rem_euclid(TAU);
    // The way round that passes through `mid`.
    let sweep = if (angle(bx, by) - from).rem_euclid(TAU) <= forward {
        forward
    } else {
        forward - TAU
    };
    let mut out = vec![start];
    for step in 1..ARC_SEGMENTS {
        let t = from + sweep * step as f64 / ARC_SEGMENTS as f64;
        out.push([
            (ux + r * t.cos()).round() as i64,
            (uy + r * t.sin()).round() as i64,
        ]);
    }
    out.push(end);
    out
}

/// The polygon inscribed in the circle about `center` through `edge`.
fn circle(center: Point, edge: Point) -> Vec<Point> {
    let r = ((edge[0] - center[0]) as f64).hypot((edge[1] - center[1]) as f64);
    (0..ARC_SEGMENTS)
        .map(|k| {
            let t = TAU * k as f64 / ARC_SEGMENTS as f64;
            [
                center[0] + (r * t.cos()).round() as i64,
                center[1] + (r * t.sin()).round() as i64,
            ]
        })
        .collect()
}

/// The four corners of the axis-aligned rectangle on corners `a` and `b`, in drawing order.
fn rectangle(a: Point, b: Point) -> Vec<Point> {
    vec![a, [b[0], a[1]], b, [a[0], b[1]]]
}

/// One board graphic on `Edge.Cuts` as a piece, `None` for one that draws no outline.
fn board_piece(g: &GraphicItem) -> Result<Option<Piece>> {
    let item = match &g.uuid {
        Some(uuid) => format!("{} {uuid}", g.construct),
        None => format!("{} at node {}", g.construct, g.node),
    };
    let p = &g.points;
    let (points, closed) = match (g.construct.as_str(), p.len()) {
        ("gr_line", 2) => (p.clone(), false),
        ("gr_arc", 3) => (arc(p[0], p[1], p[2]), false),
        ("gr_rect", 2) => (rectangle(p[0], p[1]), true),
        // The board reader takes `start`, `mid`, `end`, `center` in that order, so a circle's
        // point on its edge comes before its centre.
        ("gr_circle", 2) => (circle(p[1], p[0]), true),
        ("gr_poly", n) if n >= 3 => (p.clone(), true),
        ("gr_curve", 4) => (
            flatten_bezier([p[0], p[1], p[2], p[3]])
                .map_err(|why| format!("the Edge.Cuts {item}: {why}"))?,
            false,
        ),
        ("gr_line" | "gr_arc" | "gr_rect" | "gr_circle" | "gr_poly" | "gr_curve", n) => {
            return Err(format!(
                "the Edge.Cuts {item} states {n} point(s), which draw no {}",
                g.construct
            ));
        }
        _ => return Ok(None),
    };
    Ok(Some(Piece {
        points,
        closed,
        item,
    }))
}

/// The pieces a placement draws on `Edge.Cuts`, on the board: each local point turned by the
/// placement's angle and moved to its anchor, as [`Placement::pad_at`] places a pad. A back
/// placement is stored already mirrored, so nothing more is flipped.
fn footprint_pieces(placement: &Placement, out: &mut Vec<Piece>) {
    let place = |p: &Point| {
        let turned = rotate(*p, placement.rotation_mdeg);
        [placement.at[0] + turned[0], placement.at[1] + turned[1]]
    };
    let owner = placement.reference().unwrap_or(&placement.uuid);
    for (k, graphic) in placement.footprint.graphics.iter().enumerate() {
        let item = |what: &str| format!("{owner} {what} #{}", k + 1);
        let piece = match graphic {
            FpGraphic::Line {
                start, end, layer, ..
            } if layer == EDGE_CUTS => Piece {
                points: vec![place(start), place(end)],
                closed: false,
                item: item("fp_line"),
            },
            FpGraphic::Arc {
                start,
                mid,
                end,
                layer,
                ..
            } if layer == EDGE_CUTS => Piece {
                points: arc(place(start), place(mid), place(end)),
                closed: false,
                item: item("fp_arc"),
            },
            FpGraphic::Rect {
                start, end, layer, ..
            } if layer == EDGE_CUTS => Piece {
                points: rectangle(*start, *end).iter().map(place).collect(),
                closed: true,
                item: item("fp_rect"),
            },
            FpGraphic::Circle { center, end, layer } if layer == EDGE_CUTS => Piece {
                points: circle(place(center), place(end)),
                closed: true,
                item: item("fp_circle"),
            },
            FpGraphic::Poly { points, layer } if layer == EDGE_CUTS && points.len() >= 3 => Piece {
                points: points.iter().map(place).collect(),
                closed: true,
                item: item("fp_poly"),
            },
            _ => continue,
        };
        out.push(piece);
    }
}

fn near(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() <= JOIN_TOLERANCE && (a[1] - b[1]).abs() <= JOIN_TOLERANCE
}

/// The closed contours the pieces make, each open piece joined to the next one whose end meets
/// it. An end nothing continues from refuses the outline there.
fn chain(pieces: Vec<Piece>) -> Result<Vec<Contour>> {
    let mut contours = Vec::new();
    let mut open = Vec::new();
    for piece in pieces {
        if piece.closed {
            contours.push(Contour {
                points: piece.points,
                items: vec![piece.item],
            });
        } else {
            open.push(piece);
        }
    }
    while !open.is_empty() {
        let first = open.remove(0);
        let mut points = first.points;
        let mut items = vec![first.item];
        loop {
            let (Some(&head), Some(&tail)) = (points.first(), points.last()) else {
                break;
            };
            if points.len() > 2 && near(head, tail) {
                points.pop();
                break;
            }
            let meets = |p: &Piece| {
                p.points.first().is_some_and(|&s| near(s, tail))
                    || p.points.last().is_some_and(|&e| near(e, tail))
            };
            let Some(k) = open.iter().position(meets) else {
                return Err(format!(
                    "the Edge.Cuts outline is open at ({}, {}) mm, where {} ends and nothing continues",
                    nm_to_mm(tail[0]),
                    nm_to_mm(tail[1]),
                    items.last().map_or("", String::as_str)
                ));
            };
            let mut next = open.remove(k);
            if !next.points.first().is_some_and(|&s| near(s, tail)) {
                next.points.reverse();
            }
            points.extend(next.points.into_iter().skip(1));
            items.push(next.item);
        }
        contours.push(Contour { points, items });
    }
    Ok(contours)
}

/// The board's outline and its cutouts, from everything drawn on `Edge.Cuts`.
pub fn outline(board: &BoardFile) -> Result<(Contour, Vec<Contour>)> {
    let mut pieces = Vec::new();
    for graphic in board.edge_cuts() {
        if let Some(piece) = board_piece(graphic)? {
            pieces.push(piece);
        }
    }
    for placement in board.placements() {
        footprint_pieces(placement, &mut pieces);
    }
    if pieces.is_empty() {
        return Err("the board has no Edge.Cuts outline".into());
    }
    if pieces.len() > MAX_EDGE_ITEMS {
        return Err(format!(
            "the board draws {} Edge.Cuts items, past the {MAX_EDGE_ITEMS} one outline is chained from",
            pieces.len()
        ));
    }
    let mut contours = chain(pieces)?;
    let largest = contours
        .iter()
        .enumerate()
        .max_by_key(|(_, c)| c.area())
        .map(|(k, _)| k)
        .ok_or("the Edge.Cuts items close no contour")?;
    let board_outline = contours.remove(largest);
    for cut in &contours {
        if !cut.points.iter().all(|&p| board_outline.contains(p)) {
            return Err(format!(
                "the Edge.Cuts contour drawn by {} is not inside the board drawn by {}",
                cut.items.join(", "),
                board_outline.items.join(", ")
            ));
        }
    }
    Ok((board_outline, contours))
}

/// The board's accepted frame: its [`outline`], every hole through it and every placement.
pub fn frame(board: &BoardFile) -> Result<Frame> {
    let (outline, cutouts) = outline(board)?;
    let copper = board.copper_layers();
    let mut holes = Vec::new();
    let mut seats = Vec::new();
    for placement in board.placements() {
        let owner = placement.reference().unwrap_or(&placement.uuid);
        for pad in &placement.footprint.pads {
            let Some(drill) = pad.drill else { continue };
            holes.push(BoardHole {
                of: HoleOf::Pad(PadRef {
                    footprint: placement.uuid.clone(),
                    pad: pad.number.clone(),
                }),
                name: if pad.number.is_empty() {
                    format!("{owner} hole")
                } else {
                    format!("{owner}.{}", pad.number)
                },
                at: placement.pad_at(pad),
                hole: drill.hole,
                rotation_mdeg: pad.rotation_mdeg.rem_euclid(360_000),
                plated: pad.kind == PadKind::ThruHole,
                layers: pad.copper_layers(&copper),
            });
        }
        seats.push(Seat {
            uuid: placement.uuid.clone(),
            reference: placement.reference().map(str::to_owned),
            lib_id: placement.lib_id.clone(),
            at: placement.at,
            rotation_mdeg: placement.rotation_mdeg.rem_euclid(360_000),
            side: placement.side,
            path: placement.path.clone(),
        });
    }
    for via in board.vias() {
        let span = board.via_span(via, &copper)?;
        holes.push(BoardHole {
            of: HoleOf::Via(via.uuid.clone()),
            name: format!("via {}", via.uuid),
            at: via.at,
            hole: DrillHole::Circle(via.drill),
            rotation_mdeg: 0,
            plated: true,
            layers: copper.iter().filter(|l| span.contains(*l)).cloned().collect(),
        });
    }
    Ok(Frame {
        outline,
        cutouts,
        holes,
        seats,
    })
}
