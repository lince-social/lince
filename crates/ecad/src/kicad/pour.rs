//! Copper pours, thermal reliefs and keepouts on a KiCad board (Ailuros 11, "Support … copper
//! pours, thermal reliefs and keepouts").
//!
//! A **pour** is a KiCad `(zone ...)` on a net: the outline the builder drew and the copper that
//! fills it. A **keepout** is a rule area, a zone with `(keepout ...)` that forbids tracks, vias,
//! pads, pours or footprints inside its outline on its layers. [`zone_node`] writes either as
//! KiCad 10 stores it; [`Change::AddZone`] places it and [`Change::SetZoneFill`] replaces a
//! pour's fill.
//!
//! **Filling** ([`fill_layer`]) is computed, not copied: the outline is laid on a grid of
//! [`CELL`] squares and a square is copper only when the whole square keeps the pour's clearance
//! from every piece of copper of another net, every unplated hole and slot, every keepout that
//! forbids pours on that layer, keeps the edge clearance from every board edge and cutout, and
//! lies inside the pour's outline. A square is tested by the distance from its centre grown by
//! half its diagonal, so the clearance is never undercut; the copper is at most one diagonal
//! short of what an exact offset would give. Copper of the pour's own net is joined two ways: a
//! track, a via and a pad connected solid are simply covered; a pad with a **thermal relief** is
//! ringed by the thermal gap and joined by four spokes of the thermal bridge width along the
//! pad's own axes, turned with the pad. Copper thinner than the minimum width is opened away
//! (eroded and grown back by half of it), and any island of fill that touches no copper of its
//! net is removed, as KiCad removes it. Pours are filled from the highest priority down, each
//! keeping clear of the fill of other nets already laid. The fill is written as rectangles, one
//! per run of squares, which touch edge to edge so the copper partition
//! ([`BoardFile::islands`]) reads them as one piece.
use crate::kicad::board::{BoardFile, ItemRef, Keepout, PadConnection, PourSettings, Shape, Zone};
use crate::kicad::edit::{self, Change, Edit, Target};
use crate::kicad::footprint::{DrillHole, PadKind};
use crate::kicad::frame;
use crate::kicad::sexpr::{Atom, Node, Source};
use crate::kicad::{nm_to_mm, rotate};
use crate::{Point, Result};
use std::collections::BTreeMap;

/// The fill grid's square, nm (0.1 mm).
pub const CELL: i64 = 100_000;
/// The most squares one pour layer is filled over.
pub const MAX_CELLS: usize = 4_000_000;
/// The most rectangles one pour layer's fill is written as.
pub const MAX_FILL_POLYGONS: usize = 4096;
/// Half a square's diagonal, rounded up: how far a square reaches from its centre.
pub const REACH: i64 = 70_711;

/// A zone to draw: a pour when `keepout` is `None`, a rule area otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneDraft {
    /// The pour's net; `None` for a keepout.
    pub net: Option<String>,
    /// The copper layers it covers.
    pub layers: Vec<String>,
    /// The outline, 3 to [`crate::MAX_OUTLINE`] corners in drawing order.
    pub outline: Vec<Point>,
    /// What a keepout forbids.
    pub keepout: Option<Keepout>,
    /// How a pour is filled.
    pub settings: PourSettings,
    /// The fill, each polygon on one layer; empty for a keepout.
    pub fills: Vec<(String, Vec<Point>)>,
}

fn num(v: i64) -> Node {
    Node::Atom(Atom::number(nm_to_mm(v)))
}

fn pts(points: &[Point]) -> Node {
    Node::list(
        "pts",
        points
            .iter()
            .map(|p| Node::list("xy", vec![num(p[0]), num(p[1])]))
            .collect(),
    )
}

/// The `(filled_polygon ...)` of one fill polygon.
pub(crate) fn filled_node(layer: &str, points: &[Point]) -> Node {
    Node::list(
        "filled_polygon",
        vec![
            Node::list("layer", vec![Node::Atom(Atom::string(layer))]),
            pts(points),
        ],
    )
}

/// The `(zone ...)` KiCad 10 stores for `zone`, or why it is no zone.
pub(crate) fn zone_node(zone: &ZoneDraft, uuid: &str) -> Result<Node> {
    let n = zone.outline.len();
    if !(3..=crate::MAX_OUTLINE).contains(&n) {
        return Err(format!(
            "a zone outline has 3 to {} corners, not {n}",
            crate::MAX_OUTLINE
        ));
    }
    if let Some(p) = zone.outline.iter().find(|p| !crate::valid_point(**p)) {
        return Err(format!(
            "({}, {}) mm is outside the board frame",
            nm_to_mm(p[0]),
            nm_to_mm(p[1])
        ));
    }
    if area2(&zone.outline) == 0 {
        return Err("a zone outline encloses no area".to_owned());
    }
    if zone.layers.is_empty() {
        return Err("a zone covers at least one copper layer".to_owned());
    }
    let mut items = Vec::new();
    match (&zone.net, &zone.keepout) {
        (Some(net), None) if !net.trim().is_empty() => {
            items.push(Node::list(
                "net",
                vec![Node::Atom(Atom::string(net.trim()))],
            ));
        }
        (_, None) => return Err("a copper pour carries a net".to_owned()),
        (Some(_), Some(_)) => return Err("a keepout carries no net".to_owned()),
        (None, Some(_)) => {}
    }
    let layers: Vec<Node> = zone
        .layers
        .iter()
        .map(|l| Node::Atom(Atom::string(l.as_str())))
        .collect();
    items.push(Node::list(
        if layers.len() == 1 { "layer" } else { "layers" },
        layers,
    ));
    items.push(Node::list("uuid", vec![Node::Atom(Atom::string(uuid))]));
    items.push(Node::list(
        "hatch",
        vec![Node::Atom(Atom::symbol("edge")), num(500_000)],
    ));
    let s = &zone.settings;
    let mut connect = Vec::new();
    match s.connection {
        PadConnection::Thermal => {}
        PadConnection::Solid => connect.push(Node::Atom(Atom::symbol("yes"))),
        PadConnection::None => connect.push(Node::Atom(Atom::symbol("no"))),
        PadConnection::ThruHoleThermal => {
            connect.push(Node::Atom(Atom::symbol("thru_hole_only")));
        }
    }
    connect.push(Node::list("clearance", vec![num(s.clearance)]));
    items.push(Node::list("connect_pads", connect));
    items.push(Node::list("min_thickness", vec![num(s.min_thickness)]));
    items.push(Node::list(
        "filled_areas_thickness",
        vec![Node::Atom(Atom::symbol("no"))],
    ));
    if let Some(k) = zone.keepout {
        if !zone.fills.is_empty() {
            return Err("a keepout is never filled".to_owned());
        }
        let rule = |what: &str, forbidden: bool| {
            Node::list(
                what,
                vec![Node::Atom(Atom::symbol(if forbidden {
                    "not_allowed"
                } else {
                    "allowed"
                }))],
            )
        };
        items.push(Node::list(
            "keepout",
            vec![
                rule("tracks", k.tracks),
                rule("vias", k.vias),
                rule("pads", k.pads),
                rule("copperpour", k.copperpour),
                rule("footprints", k.footprints),
            ],
        ));
    }
    let mut fill = Vec::new();
    if zone.keepout.is_none() {
        fill.push(Node::Atom(Atom::symbol("yes")));
    }
    fill.push(Node::list("thermal_gap", vec![num(s.thermal_gap)]));
    fill.push(Node::list(
        "thermal_bridge_width",
        vec![num(s.thermal_bridge_width)],
    ));
    items.push(Node::list("fill", fill));
    items.push(Node::list("polygon", vec![pts(&zone.outline)]));
    for (layer, points) in &zone.fills {
        if !zone.layers.contains(layer) {
            return Err(format!("a fill on {layer} lies off the zone's layers"));
        }
        items.push(filled_node(layer, points));
    }
    Ok(Node::list("zone", items))
}

/// Twice the signed area a polygon encloses.
fn area2(points: &[Point]) -> i128 {
    let n = points.len();
    (0..n)
        .map(|k| {
            let ([x0, y0], [x1, y1]) = (points[k], points[(k + 1) % n]);
            i128::from(x0) * i128::from(y1) - i128::from(x1) * i128::from(y0)
        })
        .sum()
}

/// A grid of [`CELL`] squares over a box of the board.
struct Grid {
    origin: Point,
    nx: usize,
    ny: usize,
}

impl Grid {
    fn over(low: Point, high: Point) -> Result<Self> {
        let origin = [
            low[0].div_euclid(CELL) * CELL,
            low[1].div_euclid(CELL) * CELL,
        ];
        let nx = ((high[0] - origin[0]) / CELL + 1).max(1) as usize;
        let ny = ((high[1] - origin[1]) / CELL + 1).max(1) as usize;
        if nx.saturating_mul(ny) > MAX_CELLS {
            return Err(format!(
                "a pour of {} × {} mm is past the {MAX_CELLS} square fill limit",
                nm_to_mm(high[0] - low[0]),
                nm_to_mm(high[1] - low[1])
            ));
        }
        Ok(Self { origin, nx, ny })
    }
    fn centre(&self, i: usize, j: usize) -> Point {
        [
            self.origin[0] + i as i64 * CELL + CELL / 2,
            self.origin[1] + j as i64 * CELL + CELL / 2,
        ]
    }
    /// Every square whose centre lies within `reach` of `shape`.
    fn each_near(&self, shape: &Shape, reach: i64, mut f: impl FnMut(usize)) {
        let (lo, hi) = shape.bounds();
        let i0 = (lo[0] - reach - self.origin[0]).div_euclid(CELL).max(0);
        let j0 = (lo[1] - reach - self.origin[1]).div_euclid(CELL).max(0);
        let i1 = (hi[0] + reach - self.origin[0])
            .div_euclid(CELL)
            .min(self.nx as i64 - 1);
        let j1 = (hi[1] + reach - self.origin[1])
            .div_euclid(CELL)
            .min(self.ny as i64 - 1);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let (i, j) = (i as usize, j as usize);
                let probe = Shape::Disc {
                    center: self.centre(i, j),
                    radius: reach,
                };
                if probe.touches(shape) {
                    f(j * self.nx + i);
                }
            }
        }
    }
}

/// The hole of an unplated pad as a copper-free shape: a disc, or a capsule for a slot turned
/// with its pad.
pub(crate) fn hole_shape(at: Point, hole: DrillHole, rotation_mdeg: i32) -> Shape {
    match hole {
        DrillHole::Circle(d) => Shape::Disc {
            center: at,
            radius: d / 2,
        },
        DrillHole::Oval([w, h]) => {
            let radius = w.min(h) / 2;
            let reach = (w.max(h) / 2 - radius).max(0);
            let axis = rotate(if w >= h { [reach, 0] } else { [0, reach] }, rotation_mdeg);
            Shape::Capsule {
                a: [at[0] - axis[0], at[1] - axis[1]],
                b: [at[0] + axis[0], at[1] + axis[1]],
                radius,
            }
        }
    }
}

/// Every unplated hole and slot of `board`, named, as the shape no copper may reach.
pub(crate) fn unplated_holes(board: &BoardFile) -> Vec<(String, Shape)> {
    let mut out = Vec::new();
    for placement in board.placements() {
        for pad in &placement.footprint.pads {
            if !matches!(pad.kind, PadKind::NpThruHole) {
                continue;
            }
            let Some(drill) = pad.drill else { continue };
            let name = format!(
                "the unplated {} of {}",
                match drill.hole {
                    DrillHole::Circle(_) => "hole",
                    DrillHole::Oval(_) => "slot",
                },
                placement.reference().unwrap_or("?")
            );
            out.push((
                name,
                hole_shape(placement.pad_at(pad), drill.hole, pad.rotation_mdeg),
            ));
        }
    }
    out
}

/// The keepouts of `board` that forbid `what` on `layer`, named, as their outline polygons.
pub(crate) fn keepouts(
    board: &BoardFile,
    layer: &str,
    what: impl Fn(&Keepout) -> bool,
) -> Vec<(String, Shape)> {
    let copper = board.copper_layers();
    board
        .zones()
        .iter()
        .filter(|z| z.keepout.as_ref().is_some_and(&what))
        .filter(|z| z.outline.len() >= 3 && z.copper_layers(&copper).iter().any(|l| l == layer))
        .map(|z| {
            (
                format!("keepout {}", z.uuid),
                Shape::Polygon {
                    points: z.outline.clone(),
                },
            )
        })
        .collect()
}

/// The edges of the board's outline and cutouts.
pub(crate) fn edges(board: &BoardFile) -> Result<Vec<(Point, Point)>> {
    let (outline, cutouts) = frame::outline(board)?;
    let mut out = Vec::new();
    for contour in std::iter::once(&outline).chain(&cutouts) {
        let n = contour.points.len();
        for k in 0..n {
            out.push((contour.points[k], contour.points[(k + 1) % n]));
        }
    }
    Ok(out)
}

/// A fill already laid this round, which pours of lower priority keep clear of.
#[derive(Clone, Debug)]
pub struct Laid {
    pub net: String,
    pub layer: String,
    pub polygons: Vec<Vec<Point>>,
}

/// How a pad of a pour's own net joins it, after the pad's own `(zone_connect n)`.
fn joining(board: &BoardFile, zone: &Zone, pad_node: usize, through: bool) -> PadConnection {
    let own = board
        .source()
        .child_named(pad_node, "zone_connect")
        .and_then(|i| board.source().node(i))
        .and_then(|n| n.text(1))
        .and_then(|t| t.parse::<u8>().ok());
    let mode = match own {
        Some(0) => PadConnection::None,
        Some(1) => PadConnection::Thermal,
        Some(2) => PadConnection::Solid,
        Some(3) => PadConnection::ThruHoleThermal,
        _ => zone.settings.connection,
    };
    match mode {
        PadConnection::ThruHoleThermal if through => PadConnection::Thermal,
        PadConnection::ThruHoleThermal => PadConnection::Solid,
        other => other,
    }
}

/// The fill of pour `zone` on `layer` of `board`, as rectangles: see the module notes. `laid`
/// holds the fills of higher priority laid this round; `edge` is the copper-to-edge clearance.
pub fn fill_layer(
    board: &BoardFile,
    zone: &Zone,
    layer: &str,
    laid: &[Laid],
    edge: i64,
) -> Result<Vec<Vec<Point>>> {
    let net = zone
        .net
        .as_deref()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| format!("zone {} carries no net, so it is not filled", zone.uuid))?;
    if zone.keepout.is_some() {
        return Err(format!(
            "zone {} is a keepout, which is never filled",
            zone.uuid
        ));
    }
    if zone.outline.len() < 3 {
        return Err(format!("zone {} has no outline to fill", zone.uuid));
    }
    let s = zone.settings;
    let mut low = [i64::MAX; 2];
    let mut high = [i64::MIN; 2];
    for p in &zone.outline {
        for k in 0..2 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    let grid = Grid::over(low, high)?;
    let cells = grid.nx * grid.ny;
    // Inside the zone's outline and the board's, every square whole.
    let outline = Shape::Polygon {
        points: zone.outline.clone(),
    };
    let (board_outline, cutouts) = frame::outline(board)?;
    let mut base = vec![false; cells];
    for j in 0..grid.ny {
        for i in 0..grid.nx {
            let c = grid.centre(i, j);
            let at = Shape::Disc {
                center: c,
                radius: 0,
            };
            base[j * grid.nx + i] = at.touches(&outline)
                && board_outline.contains(c)
                && !cutouts.iter().any(|k| k.contains(c));
        }
    }
    let n = zone.outline.len();
    for k in 0..n {
        let side = Shape::Capsule {
            a: zone.outline[k],
            b: zone.outline[(k + 1) % n],
            radius: 0,
        };
        grid.each_near(&side, REACH, |c| base[c] = false);
    }
    for (a, b) in edges(board)? {
        grid.each_near(&Shape::Capsule { a, b, radius: 0 }, edge + REACH, |c| {
            base[c] = false;
        });
    }
    for (_, hole) in unplated_holes(board) {
        grid.each_near(&hole, s.clearance + REACH, |c| base[c] = false);
    }
    for (_, area) in keepouts(board, layer, |k| k.copperpour) {
        grid.each_near(&area, REACH, |c| base[c] = false);
    }
    for other in laid.iter().filter(|l| l.layer == layer && l.net != net) {
        for points in &other.polygons {
            let shape = Shape::Polygon {
                points: points.clone(),
            };
            grid.each_near(&shape, s.clearance + REACH, |c| base[c] = false);
        }
    }
    // Copper of every other net keeps the clearance; copper of this net anchors the fill, and a
    // pad joined by a thermal relief is ringed by the gap and crossed by its spokes.
    let copper = board.copper_layers();
    let mut anchor = vec![false; cells];
    let mut ring = vec![false; cells];
    let mut spoke = vec![false; cells];
    for piece in board.pieces(&copper)? {
        if !piece.layers.contains(layer) || matches!(piece.item, ItemRef::Zone(..)) {
            continue;
        }
        if piece.net.as_deref() != Some(net) {
            for shape in &piece.shapes {
                grid.each_near(shape, s.clearance + REACH, |c| base[c] = false);
            }
            continue;
        }
        let ItemRef::Pad(pad_ref) = &piece.item else {
            for shape in &piece.shapes {
                grid.each_near(shape, REACH, |c| anchor[c] = true);
            }
            continue;
        };
        let placement = board
            .placement(&pad_ref.footprint)
            .ok_or_else(|| format!("pad {} lost its placement", pad_ref.pad))?;
        let pad = placement.footprint.pad(&pad_ref.pad).ok_or_else(|| {
            format!("placement {} lost pad {}", placement.uuid, pad_ref.pad)
        })?;
        match joining(board, zone, pad.node, matches!(pad.kind, PadKind::ThruHole)) {
            PadConnection::Solid | PadConnection::ThruHoleThermal => {
                for shape in &piece.shapes {
                    grid.each_near(shape, REACH, |c| anchor[c] = true);
                }
            }
            PadConnection::None => {
                for shape in &piece.shapes {
                    grid.each_near(shape, s.clearance + REACH, |c| base[c] = false);
                }
            }
            PadConnection::Thermal => {
                let spin = pad.rotation_mdeg;
                let offset = pad.drill.map_or([0, 0], |d| rotate(d.offset, spin));
                let hole = placement.pad_at(pad);
                let centre = [hole[0] + offset[0], hole[1] + offset[1]];
                let half = s.thermal_bridge_width / 2;
                for shape in &piece.shapes {
                    grid.each_near(shape, s.thermal_gap + REACH, |c| {
                        ring[c] = true;
                        let at = grid.centre(c % grid.nx, c / grid.nx);
                        let local = rotate([at[0] - centre[0], at[1] - centre[1]], -spin);
                        if local[0].abs() <= half || local[1].abs() <= half {
                            spoke[c] = true;
                        }
                    });
                    grid.each_near(shape, REACH, |c| anchor[c] = true);
                }
            }
        }
    }
    // The body of the fill, opened by the minimum width; then the spokes across the gap.
    let body: Vec<bool> = (0..cells).map(|c| base[c] && !ring[c]).collect();
    let radius = (((s.min_thickness + CELL - 1) / CELL) / 2).max(0) as usize;
    let opened = open(&body, grid.nx, grid.ny, radius);
    let filled: Vec<bool> = (0..cells)
        .map(|c| opened[c] || (base[c] && ring[c] && spoke[c]))
        .collect();
    // Keep only the islands that touch copper of the pour's own net.
    let mut kept = vec![false; cells];
    let mut seen = vec![false; cells];
    for start in 0..cells {
        if !filled[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        let mut members = Vec::new();
        let mut joined = false;
        seen[start] = true;
        while let Some(c) = stack.pop() {
            members.push(c);
            joined |= anchor[c];
            let (i, j) = (c % grid.nx, c / grid.nx);
            let mut next = Vec::with_capacity(4);
            if i > 0 {
                next.push(c - 1);
            }
            if i + 1 < grid.nx {
                next.push(c + 1);
            }
            if j > 0 {
                next.push(c - grid.nx);
            }
            if j + 1 < grid.ny {
                next.push(c + grid.nx);
            }
            for m in next {
                if filled[m] && !seen[m] {
                    seen[m] = true;
                    stack.push(m);
                }
            }
        }
        if joined {
            for c in members {
                kept[c] = true;
            }
        }
    }
    let polygons = rectangles(&kept, &grid);
    if polygons.len() > MAX_FILL_POLYGONS {
        return Err(format!(
            "the fill of zone {} on {layer} needs {} rectangles, past the {MAX_FILL_POLYGONS} limit",
            zone.uuid,
            polygons.len()
        ));
    }
    Ok(polygons)
}

/// `mask` eroded and grown back by a square of `radius` squares each way: what survives is
/// every part at least `2 radius + 1` squares wide.
fn open(mask: &[bool], nx: usize, ny: usize, radius: usize) -> Vec<bool> {
    if radius == 0 {
        return mask.to_vec();
    }
    let window = |i: usize, j: usize| {
        let (i0, i1) = (i.saturating_sub(radius), (i + radius).min(nx - 1));
        let (j0, j1) = (j.saturating_sub(radius), (j + radius).min(ny - 1));
        (i0, i1, j0, j1)
    };
    let mut eroded = vec![false; mask.len()];
    for j in 0..ny {
        for i in 0..nx {
            // A square at the grid's border has no neighbours past it, so it erodes away.
            if i < radius || j < radius || i + radius >= nx || j + radius >= ny {
                continue;
            }
            let (i0, i1, j0, j1) = window(i, j);
            eroded[j * nx + i] = (j0..=j1).all(|y| (i0..=i1).all(|x| mask[y * nx + x]));
        }
    }
    let mut grown = vec![false; mask.len()];
    for j in 0..ny {
        for i in 0..nx {
            if !eroded[j * nx + i] {
                continue;
            }
            let (i0, i1, j0, j1) = window(i, j);
            for y in j0..=j1 {
                for x in i0..=i1 {
                    grown[y * nx + x] = true;
                }
            }
        }
    }
    grown
}

/// The squares of `mask` as rectangles: each run of a row, joined with the identical runs of
/// the rows below it.
fn rectangles(mask: &[bool], grid: &Grid) -> Vec<Vec<Point>> {
    let corners = |(i0, i1): (usize, usize), j0: usize, j1: usize| -> Vec<Point> {
        let x0 = grid.origin[0] + i0 as i64 * CELL;
        let x1 = grid.origin[0] + i1 as i64 * CELL;
        let y0 = grid.origin[1] + j0 as i64 * CELL;
        let y1 = grid.origin[1] + j1 as i64 * CELL;
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    };
    let mut open: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut out = Vec::new();
    for j in 0..=grid.ny {
        let mut runs = Vec::new();
        if j < grid.ny {
            let mut i = 0;
            while i < grid.nx {
                if mask[j * grid.nx + i] {
                    let start = i;
                    while i < grid.nx && mask[j * grid.nx + i] {
                        i += 1;
                    }
                    runs.push((start, i));
                } else {
                    i += 1;
                }
            }
        }
        let mut next = BTreeMap::new();
        for run in runs {
            let from = open.remove(&run).unwrap_or(j);
            next.insert(run, from);
        }
        for (run, from) in std::mem::take(&mut open) {
            out.push(corners(run, from, j));
        }
        open = next;
    }
    out
}

/// One pour refilled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refilled {
    pub uuid: String,
    pub net: String,
    /// Each layer with the rectangles its fill now takes.
    pub layers: Vec<(String, usize)>,
    /// The fill, each polygon on one layer.
    pub fills: Vec<(String, Vec<Point>)>,
    /// Whether it differs from the fill the board stores.
    pub changed: bool,
}

/// Every pour of `board` filled afresh, from the highest priority down.
pub fn refill_all(board: &BoardFile, edge: i64) -> Result<Vec<Refilled>> {
    let copper = board.copper_layers();
    let mut pours: Vec<&Zone> = board
        .zones()
        .iter()
        .filter(|z| z.keepout.is_none() && z.net.as_deref().is_some_and(|n| !n.is_empty()))
        .collect();
    pours.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.uuid.cmp(&b.uuid)));
    let mut laid: Vec<Laid> = Vec::new();
    let mut out = Vec::new();
    for zone in pours {
        let net = zone.net.clone().unwrap_or_default();
        let mut fills = Vec::new();
        let mut layers = Vec::new();
        for layer in zone.copper_layers(&copper) {
            let polygons = fill_layer(board, zone, &layer, &laid, edge)?;
            layers.push((layer.clone(), polygons.len()));
            for p in &polygons {
                fills.push((layer.clone(), p.clone()));
            }
            laid.push(Laid {
                net: net.clone(),
                layer,
                polygons,
            });
        }
        let changed = fills != zone.polygons;
        out.push(Refilled {
            uuid: zone.uuid.clone(),
            net,
            layers,
            fills,
            changed,
        });
    }
    Ok(out)
}

/// The edits that refill every pour of `board` (the KiCad file `file`) whose fill no longer
/// matches its copper, with what each pour now takes.
pub fn refill(board: &BoardFile, file: &str, edge: i64) -> Result<(Vec<Edit>, Vec<Refilled>)> {
    let all = refill_all(board, edge)?;
    let edits = all
        .iter()
        .filter(|r| r.changed)
        .map(|r| Edit {
            file: file.to_owned(),
            target: Target::Zone {
                uuid: r.uuid.clone(),
            },
            change: Change::SetZoneFill {
                fills: r.fills.clone(),
            },
        })
        .collect();
    Ok((edits, all))
}

/// `edits` on `board` (the KiCad file `file`) followed by the refill of every pour the edited
/// copper leaves out of date, computed on the board as the edits leave it: a pour the edits add
/// carries its fill, and every other pour whose fill changes gets [`Change::SetZoneFill`]. A
/// board without pours takes `edits` unchanged.
pub fn with_refill(
    board: &BoardFile,
    file: &str,
    mut edits: Vec<Edit>,
    edge: i64,
) -> Result<Vec<Edit>> {
    let adds_pour = edits
        .iter()
        .any(|e| matches!(&e.change, Change::AddZone { zone, .. } if zone.keepout.is_none()));
    if !adds_pour && !board.zones().iter().any(|z| z.keepout.is_none()) {
        return Ok(edits);
    }
    let mut files: BTreeMap<String, Source> =
        BTreeMap::from([(file.to_owned(), board.source().clone())]);
    let staged = edit::apply(&mut files, &edits)?;
    let bytes = staged
        .bytes
        .get(file)
        .ok_or_else(|| format!("{file}: the edits left no board to refill"))?;
    let after = BoardFile::parse(file, bytes)?;
    for refilled in refill_all(&after, edge)? {
        if let Some(added) = edits.iter_mut().find_map(|e| match &mut e.change {
            Change::AddZone { zone, uuid } if *uuid == refilled.uuid => Some(zone),
            _ => None,
        }) {
            added.fills = refilled.fills;
            continue;
        }
        let stored = board.zones().iter().find(|z| z.uuid == refilled.uuid);
        if stored.is_some_and(|z| z.polygons != refilled.fills) {
            edits.push(Edit {
                file: file.to_owned(),
                target: Target::Zone {
                    uuid: refilled.uuid.clone(),
                },
                change: Change::SetZoneFill {
                    fills: refilled.fills,
                },
            });
        }
    }
    Ok(edits)
}

/// The pours of `board` in words: each with its net, layers, stored fill and whether that fill
/// still matches the copper; then each keepout with what it forbids.
pub fn pours_text(board: &BoardFile, edge: i64) -> String {
    let fresh = match refill_all(board, edge) {
        Ok(all) => all,
        Err(why) => return format!("the pours cannot be filled: {why}"),
    };
    let copper = board.copper_layers();
    let mut lines: Vec<String> = fresh
        .iter()
        .map(|r| {
            let stored = board
                .zones()
                .iter()
                .find(|z| z.uuid == r.uuid)
                .map_or(0, |z| z.polygons.len());
            format!(
                "{} pour on {}: {stored} filled rectangle(s) · {}",
                r.net,
                r.layers
                    .iter()
                    .map(|(l, _)| l.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                if r.changed {
                    "needs refilling"
                } else {
                    "filled"
                }
            )
        })
        .collect();
    for z in board.zones().iter().filter(|z| z.keepout.is_some()) {
        let k = z.keepout.unwrap_or_default();
        let forbids: Vec<&str> = [
            ("tracks", k.tracks),
            ("vias", k.vias),
            ("pads", k.pads),
            ("pours", k.copperpour),
            ("footprints", k.footprints),
        ]
        .into_iter()
        .filter(|(_, f)| *f)
        .map(|(w, _)| w)
        .collect();
        lines.push(format!(
            "keepout on {} forbids {}",
            z.copper_layers(&copper).join(", "),
            if forbids.is_empty() {
                "nothing".to_owned()
            } else {
                forbids.join(", ")
            }
        ));
    }
    if lines.is_empty() {
        return "no pour and no keepout".to_owned();
    }
    lines.join(" · ")
}
