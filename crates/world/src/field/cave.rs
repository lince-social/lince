//! A cave carved in a field of bricks (Workspace stage 033; 08.T01, D08.1, D08.2, D08.5).
//!
//! The cave's source is its edit log: a block, four carves (open ground, a chamber between side
//! walls, the space under an overhang free on three sides, open ground past a cliff) and a
//! protected passage through the cliff, an analytic negative volume ([`Op::Protect`]) that every
//! later edit respects. Its products are extracted per changed brick ([`Products`]).
//!
//! **Simplification.** Each brick's mesh goes through the quadric simplifier
//! ([`crate::simplify::chain_locked`]) at a [`Detail`] setting, with two layers of cells at the
//! brick's border pinned (its neighbours share them: no crack) and every vertex within
//! [`LOCK`] of a protected opening pinned. Then each opening is applied again, as an analytic
//! negative volume: a triangle reaching more than [`KEEP`] inside it is taken out, so no setting
//! can close the passage ([`intrudes`]).
//!
//! **Support.** Every brick's render and collision products are published apart on stage 032's
//! channels ([`crate::support::Published`]), stamped with the cave's support revision (every edit,
//! undo or change of detail). The render product is taken at once; the collision product only at
//! the boundary, and the support the figure walks on is made of the collision products in use.
//! A product made from an older revision is refused, so a late bake never replaces a newer one.
//!
//! **Walking.** The figure walks with stage 032a's capsule walk ([`walk`]) and rests with its
//! [`drop_figure`]. Walkability on the collision product is read by vertical rays
//! ([`product_column`]): several open spans per column, so the overhang and the floor under it
//! are both walkable (D08.5). The passage is checked as keep-out prisms ([`intrusions`]) and by a
//! capsule sweep on the collision product ([`sweep`]) (D08.2); its clearance is measured by rays
//! and compared with the authored dimensions ([`Survey::clearance_as_authored`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::extract::{BrickProduct, Extraction, Products};
use super::query::{Contact, Figure, Rest, Route, Walk, capsule_contact, drop_figure, walk};
use super::{BrickKey, DistanceField, Edit, Frame, KeyMap, Log, Op, SIDE, Shape};
use crate::bvh::TriBvh;
use crate::math::Vec3;
use crate::mesh::MeshData;
use crate::simplify::chain_locked;
use crate::support::{Offer, Published};

/// Metres between samples.
pub const SAMPLE: f32 = 0.01;
/// The block the cave is carved in: its far corner (the near one is the origin).
pub const BLOCK: Vec3 = Vec3::new(1.2, 0.4, 0.55);
/// The cave's floor, the overhang's underside and the block's top (the overhang's top).
pub const FLOOR: f32 = 0.20;
pub const UNDER: f32 = 0.45;
pub const TOP: f32 = 0.55;
/// Where the overhang is free on three sides, along x.
pub const OVERHANG: [f32; 2] = [0.30, 0.42];
/// The chamber under the roof, along x, between side walls this thick.
pub const CHAMBER: [f32; 2] = [0.30, 0.60];
pub const WALL: f32 = 0.04;
/// The cliff the passage goes through, along x.
pub const CLIFF: [f32; 2] = [0.60, 0.90];
/// The protected passage: a box by its centre and half sizes (16 cm wide, 24 cm high).
pub const PASSAGE_CENTRE: Vec3 = Vec3::new(0.75, 0.20, 0.32);
pub const PASSAGE_HALF: Vec3 = Vec3::new(0.20, 0.08, 0.12);
/// The figure's line across the cave (a little off the sample grid, so that rays meet triangles
/// inside rather than on their shared edges).
pub const ROUTE_Y: f32 = 0.2017;
/// The walk: from the open ground, under the overhang, through the chamber and the passage, out
/// onto the ground past the cliff.
pub const ROUTE: Route = Route {
    from: [0.10, ROUTE_Y],
    to: [1.10, ROUTE_Y],
    start_z: FLOOR,
    stride: 0.02,
    fall: 0.1,
};
/// The column read under the overhang.
pub const OVERHANG_AT: [f32; 2] = [0.3631, ROUTE_Y];
/// Where the passage's clearance is measured from: its centre, off the sample grid.
pub const PROBE: Vec3 = Vec3::new(0.7531, 0.2017, 0.3223);
/// The walking figure: 8 cm round, 16 cm tall, climbing 4.5 cm.
pub const FIGURE: Figure = Figure {
    radius: 0.04,
    height: 0.16,
    step: 0.045,
    min_up: 0.5,
};
/// How far a measure may be from its authored dimension.
pub const TOLERANCE: f32 = SAMPLE * 0.5;
/// How deep inside an opening no triangle may reach.
pub const KEEP: f32 = SAMPLE;
/// Vertices this near an opening's surface are pinned by the simplifier.
pub const LOCK: f32 = SAMPLE * 2.0;

/// A simplification setting: the simplifier's allowed error.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Detail {
    #[default]
    Full,
    Reduced,
    Coarsest,
}

impl Detail {
    /// The next setting, round to full again.
    pub fn next(self) -> Detail {
        match self {
            Detail::Full => Detail::Reduced,
            Detail::Reduced => Detail::Coarsest,
            Detail::Coarsest => Detail::Full,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Detail::Full => "full",
            Detail::Reduced => "reduced",
            Detail::Coarsest => "coarsest",
        }
    }

    /// The simplifier's allowed error, metres (0: not simplified).
    pub fn error(self) -> f32 {
        match self {
            Detail::Full => 0.0,
            Detail::Reduced => SAMPLE * 0.5,
            Detail::Coarsest => SAMPLE * 2.0,
        }
    }
}

/// What a setting gave: triangles at full detail, in the support now, and taken out by the
/// openings applied again after the simplification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Simplification {
    pub before: usize,
    pub after: usize,
    pub cut: usize,
}

fn add_box(lo: Vec3, hi: Vec3) -> Edit {
    Edit {
        op: Op::Add,
        shape: Shape::Box {
            centre: (lo + hi) * 0.5,
            half: (hi - lo) * 0.5,
        },
    }
}

fn carve_box(lo: Vec3, hi: Vec3) -> Edit {
    Edit {
        op: Op::Subtract,
        shape: Shape::Box {
            centre: (lo + hi) * 0.5,
            half: (hi - lo) * 0.5,
        },
    }
}

/// The protected passage through the cliff.
pub fn passage() -> Edit {
    Edit {
        op: Op::Protect,
        shape: Shape::Box {
            centre: PASSAGE_CENTRE,
            half: PASSAGE_HALF,
        },
    }
}

/// The authored cave: the block, its carves and the protected passage.
pub fn authored() -> Vec<Edit> {
    let out = 0.1;
    let sky = BLOCK.z + 0.2;
    vec![
        add_box(Vec3::ZERO, BLOCK),
        // Open ground before the cave.
        carve_box(
            Vec3::new(-out, -out, FLOOR),
            Vec3::new(OVERHANG[0], BLOCK.y + out, sky),
        ),
        // The chamber under the roof, between its side walls.
        carve_box(
            Vec3::new(CHAMBER[0], WALL, FLOOR),
            Vec3::new(CHAMBER[1], BLOCK.y - WALL, UNDER),
        ),
        // Under the overhang: the roof's front, free on three sides.
        carve_box(
            Vec3::new(OVERHANG[0], -out, FLOOR),
            Vec3::new(OVERHANG[1], BLOCK.y + out, UNDER),
        ),
        // Open ground past the cliff.
        carve_box(
            Vec3::new(CLIFF[1], -out, FLOOR),
            Vec3::new(BLOCK.x + out, BLOCK.y + out, sky),
        ),
        passage(),
    ]
}

/// An addition over the passage and the cliff around it (the cliff 4 cm thicker on each side,
/// still inside the passage's length): the passage stays open, being protected.
pub fn fill_passage() -> Edit {
    add_box(Vec3::new(0.56, 0.0, FLOOR), Vec3::new(0.94, BLOCK.y, 0.50))
}

/// The overhang reaching 10 cm further over the open ground.
pub fn extend_overhang() -> Edit {
    add_box(
        Vec3::new(0.20, 0.0, UNDER),
        Vec3::new(OVERHANG[0], BLOCK.y, TOP),
    )
}

/// The field's protected openings, in the order applied.
pub fn openings(field: &DistanceField) -> Vec<Shape> {
    field
        .log()
        .applied()
        .iter()
        .filter(|e| e.op == Op::Protect)
        .map(|e| e.shape.clone())
        .collect()
}

/// Whether triangle `t` reaches deeper than `keep` inside `shape`, conservatively: the shape's
/// distance is 1-Lipschitz, so sampling the triangle at most `keep / 4` apart and allowing that
/// much leaves out no point deeper than `keep` (a triangle within `keep / 4` of it counts too).
pub fn intrudes(t: &[Vec3; 3], shape: &Shape, keep: f32) -> bool {
    let (lo, hi) = shape.bounds();
    let (tlo, thi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
    if tlo.x > hi.x || thi.x < lo.x || tlo.y > hi.y || thi.y < lo.y || tlo.z > hi.z || thi.z < lo.z
    {
        return false;
    }
    let step = keep * 0.25;
    let longest = (t[1] - t[0])
        .length()
        .max((t[2] - t[1]).length())
        .max((t[0] - t[2]).length());
    let n = ((longest / step).ceil() as usize).clamp(1, 1024);
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    for i in 0..=n {
        for j in 0..=n - i {
            let p = t[0] + e1 * (i as f32 / n as f32) + e2 * (j as f32 / n as f32);
            if shape.distance(p) < step - keep {
                return true;
            }
        }
    }
    false
}

/// Triangles of `products` reaching deeper than `keep` inside any of `openings` (the keep-out
/// prisms' check: 0 when the openings are clear).
pub fn intrusions(products: &Products, openings: &[Shape], keep: f32) -> usize {
    products
        .bricks()
        .values()
        .flat_map(|b| b.triangles())
        .filter(|t| openings.iter().any(|s| intrudes(t, s, keep)))
        .count()
}

/// Brick `key`'s product simplified at `detail`, its border cells and the vertices near an
/// opening pinned, then the openings applied again: the product and the triangles they cut.
pub fn simplify_brick(
    key: BrickKey,
    product: &BrickProduct,
    openings: &[Shape],
    sample: f32,
    detail: Detail,
) -> (BrickProduct, usize) {
    let positions: Vec<Vec3> = product
        .mesh
        .vertices
        .iter()
        .map(|v| Vec3::from_array(v.pos))
        .collect();
    let indices = &product.mesh.indices;
    let kept = if detail == Detail::Full {
        indices.clone()
    } else {
        let o = key.origin();
        let side = SIDE as i32;
        let lock = LOCK / SAMPLE * sample;
        let pinned: Vec<bool> = product
            .cells
            .iter()
            .zip(&positions)
            .map(|(c, p)| {
                let border = (0..3).any(|a| {
                    let l = c[a] - o[a];
                    l <= 0 || l >= side - 2
                });
                border || openings.iter().any(|s| s.distance(*p).abs() <= lock)
            })
            .collect();
        let mut targets = Vec::new();
        let mut t = indices.len() / 3;
        while t > 1 {
            t = t * 9 / 10;
            targets.push(t);
        }
        chain_locked(&positions, indices, &pinned, &targets, detail.error())
            .pop()
            .map_or_else(|| indices.clone(), |l| l.indices)
    };
    let keep = KEEP / SAMPLE * sample;
    let tri = |t: &[u32; 3]| {
        [
            positions[t[0] as usize],
            positions[t[1] as usize],
            positions[t[2] as usize],
        ]
    };
    let mut out: Vec<u32> = Vec::with_capacity(kept.len());
    let mut cut = 0;
    for t in kept.as_chunks::<3>().0 {
        if openings.iter().any(|s| intrudes(&tri(t), s, keep)) {
            cut += 1;
        } else {
            out.extend_from_slice(t);
        }
    }
    let tris: Vec<[Vec3; 3]> = out.as_chunks::<3>().0.iter().map(tri).collect();
    (
        BrickProduct {
            mesh: MeshData::single(product.mesh.vertices.clone(), out),
            cells: product.cells.clone(),
            collider: Arc::new(TriBvh::build(tris)),
            generation: product.generation,
        },
        cut,
    )
}

/// Where a figure could stand in a column of the collision product: an open span (its ceiling
/// infinite for the top one) and how much its floor faces up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    pub floor: f32,
    pub ceiling: f32,
    pub up: f32,
}

/// The open spans of the collision product's column at field point (`x`, `y`), bottom up, by
/// vertical rays: a surface facing up begins a span and the next facing down ends it. Several
/// spans per column: an overhang and the floor under it (D08.5).
pub fn product_column(products: &Products, x: f32, y: f32) -> Vec<Stand> {
    let down = Vec3::new(0.0, 0.0, -1.0);
    let mut hits: Vec<(f32, f32)> = Vec::new();
    for b in products.bricks().values() {
        let Some((lo, hi)) = b.collider.bounds() else {
            continue;
        };
        if x < lo.x || x > hi.x || y < lo.y || y > hi.y {
            continue;
        }
        let bottom = lo.z - 1e-3;
        let mut z = hi.z + 1e-3;
        for _ in 0..256 {
            let Some((t, face)) = b.collider.ray(Vec3::new(x, y, z), down, z - bottom) else {
                break;
            };
            hits.push((z - t, face.z));
            z -= t + 1e-5;
            if z <= bottom {
                break;
            }
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits.dedup_by(|b, a| (b.0 - a.0).abs() < 1e-4 && (b.1 > 0.0) == (a.1 > 0.0));
    let mut out = Vec::new();
    let mut open: Option<(f32, f32)> = None;
    for (z, up) in hits {
        if up > 0.0 {
            open = Some((z, up));
        } else if up < 0.0
            && let Some((floor, u)) = open.take()
        {
            out.push(Stand {
                floor,
                ceiling: z,
                up: u,
            });
        }
    }
    if let Some((floor, up)) = open {
        out.push(Stand {
            floor,
            ceiling: f32::INFINITY,
            up,
        });
    }
    out
}

/// The first surface of the collision product along a ray (unit `dir`) within `t_max`.
pub fn product_ray(products: &Products, origin: Vec3, dir: Vec3, t_max: f32) -> Option<f32> {
    products
        .bricks()
        .values()
        .filter_map(|b| b.collider.ray(origin, dir, t_max))
        .map(|(t, _)| t)
        .min_by(f32::total_cmp)
}

/// The figure swept through the passage on the collision product, its feet a centimetre above the
/// floor, a sample at a time along it: the deepest contact, if any (none: the passage is clear).
pub fn sweep(field: &DistanceField, support: &Products) -> Option<Contact> {
    let from = PASSAGE_CENTRE.x - PASSAGE_HALF.x;
    let n = (PASSAGE_HALF.x * 2.0 / SAMPLE).round() as usize;
    let mut deepest: Option<Contact> = None;
    for i in 0..=n {
        let feet = Vec3::new(from + i as f32 * SAMPLE, ROUTE_Y, FLOOR + SAMPLE);
        let (a, b) = FIGURE.segment(feet);
        if let Some(c) = capsule_contact(field, support, a, b, FIGURE.radius)
            && deepest.is_none_or(|d| c.depth > d.depth)
        {
            deepest = Some(c);
        }
    }
    deepest
}

/// What the figure found in the cave.
#[derive(Clone, Debug, PartialEq)]
pub struct Survey {
    /// The walk along [`ROUTE`].
    pub walk: Walk,
    /// The passage's width and height on the collision product, from [`PROBE`].
    pub passage: Option<[f32; 2]>,
    /// The collision product's column under the overhang.
    pub overhang: Vec<Stand>,
    /// The figure at rest on the floor under the overhang, and on the overhang's top.
    pub floor_rest: Option<Rest>,
    pub top_rest: Option<Rest>,
    /// Triangles inside the openings (the keep-out prisms).
    pub intrusions: usize,
    /// The capsule sweep's deepest contact in the passage.
    pub sweep: Option<Contact>,
}

/// Surveys the cave in `field` on the collision products `support`.
pub fn survey(field: &DistanceField, support: &Products) -> Survey {
    let walked = walk(field, support, &FIGURE, &ROUTE);
    let ray = |d: Vec3| product_ray(support, PROBE, d, 1.0);
    let passage = match (ray(Vec3::Y), ray(-Vec3::Y), ray(Vec3::Z), ray(-Vec3::Z)) {
        (Some(a), Some(b), Some(c), Some(d)) => Some([a + b, c + d]),
        _ => None,
    };
    let [x, y] = OVERHANG_AT;
    let overhang = product_column(support, x, y);
    let floor_rest = drop_figure(
        field,
        support,
        &FIGURE,
        Vec3::new(x, y, FLOOR + FIGURE.step),
        FIGURE.step + 0.05,
    );
    let top_rest = drop_figure(field, support, &FIGURE, Vec3::new(x, y, TOP + 0.1), 0.2);
    let shapes = openings(field);
    let inside = intrusions(support, &shapes, KEEP);
    Survey {
        walk: walked,
        passage,
        overhang,
        floor_rest,
        top_rest,
        intrusions: inside,
        sweep: sweep(field, support),
    }
}

impl Survey {
    /// The walk crossed the cave on its floor, under the overhang and through the passage.
    pub fn walked(&self) -> bool {
        let path = &self.walk.path;
        self.walk.blocked.is_none()
            && path
                .iter()
                .any(|r| (OVERHANG[0]..=OVERHANG[1]).contains(&r.feet.x))
            && path
                .iter()
                .any(|r| (CLIFF[0]..=CLIFF[1]).contains(&r.feet.x))
            && path.iter().all(|r| (r.feet.z - FLOOR).abs() <= TOLERANCE)
    }

    /// The height free over the floor under the overhang.
    pub fn overhang_clearance(&self) -> Option<f32> {
        self.overhang
            .iter()
            .find(|s| (s.floor - FLOOR).abs() <= TOLERANCE)
            .map(|s| s.ceiling - s.floor)
    }

    /// The passage and the space under the overhang measure as authored (within
    /// [`TOLERANCE`]), and the figure fits through with room for its step.
    pub fn clearance_as_authored(&self) -> bool {
        let Some([w, h]) = self.passage else {
            return false;
        };
        let near = |a: f32, b: f32| (a - b).abs() <= TOLERANCE;
        near(w, PASSAGE_HALF.y * 2.0)
            && near(h, PASSAGE_HALF.z * 2.0)
            && self
                .overhang_clearance()
                .is_some_and(|c| near(c, UNDER - FLOOR))
            && w > FIGURE.radius * 2.0
            && h > FIGURE.height + FIGURE.step
    }

    /// Both the floor under the overhang and the overhang's top are walkable: a span tall enough
    /// with a flat enough floor at each, and the figure at rest on each.
    pub fn both_walkable(&self) -> bool {
        let stands = |at: f32| {
            self.overhang.iter().any(|s| {
                (s.floor - at).abs() <= TOLERANCE
                    && s.ceiling - s.floor >= FIGURE.height
                    && s.up >= FIGURE.min_up
            })
        };
        let rests = |r: Option<Rest>, at: f32| {
            r.is_some_and(|r| (r.feet.z - at).abs() <= TOLERANCE && r.normal.z >= FIGURE.min_up)
        };
        stands(FLOOR) && stands(TOP) && rests(self.floor_rest, FLOOR) && rests(self.top_rest, TOP)
    }

    /// No triangle inside the passage and the capsule sweep touched nothing.
    pub fn passage_open(&self) -> bool {
        self.intrusions == 0 && self.sweep.is_none()
    }
}

/// One brick's published products: its render mesh, and its collision product.
type Channels = Published<Option<Arc<MeshData>>, Option<Arc<BrickProduct>>>;

/// The cave: its field, its products at full detail, the setting, and the products published by
/// support revision, of which the collision products in use make the support.
pub struct Cave {
    field: DistanceField,
    full: Products,
    detail: Detail,
    revision: u64,
    published: BTreeMap<BrickKey, Channels>,
    cuts: BTreeMap<BrickKey, usize>,
    support: Products,
    simplification: Simplification,
}

impl Cave {
    /// The authored cave.
    pub fn carve() -> Cave {
        Cave::from_log(Log::new(authored(), usize::MAX))
    }

    /// A cave from its edit log, at full detail.
    pub fn from_log(log: Log) -> Cave {
        let mut field = DistanceField::from_log(Frame::default(), SAMPLE, log);
        let mut full = Products::new();
        full.rebuild(&mut field);
        let mut cave = Cave {
            field,
            full,
            detail: Detail::Full,
            revision: 0,
            published: BTreeMap::new(),
            cuts: BTreeMap::new(),
            support: Products::new(),
            simplification: Simplification::default(),
        };
        cave.publish(None);
        cave
    }

    /// A cave reopened from its log's text ([`Cave::text`]).
    pub fn open(text: &str) -> Result<Cave, String> {
        let (log, sample) = Log::decode(text)?;
        if (sample - SAMPLE).abs() > f32::EPSILON {
            return Err(format!("the log is at {sample} m samples, not {SAMPLE}"));
        }
        Ok(Cave::from_log(log))
    }

    /// The edit log as text.
    pub fn text(&self) -> String {
        self.field.log().encode(SAMPLE)
    }

    pub fn field(&self) -> &DistanceField {
        &self.field
    }

    /// The products at full detail.
    pub fn products(&self) -> &Products {
        &self.full
    }

    /// The collision products in use: what the figure walks on.
    pub fn support(&self) -> &Products {
        &self.support
    }

    pub fn detail(&self) -> Detail {
        self.detail
    }

    /// The support revision: every edit, undo and change of detail.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn simplification(&self) -> Simplification {
        self.simplification
    }

    /// Edits applied.
    pub fn edits(&self) -> usize {
        self.field.log().applied().len()
    }

    /// The figure's survey of the support in use.
    pub fn survey(&self) -> Survey {
        survey(&self.field, &self.support)
    }

    /// An edit: applied, the bricks it changed extracted again and published (every brick for a
    /// new opening, whose pins and cuts reach unchanged bricks too).
    pub fn apply(&mut self, edit: Edit) -> Extraction {
        let all = edit.op == Op::Protect;
        self.field.apply(edit);
        let ex = self.full.update(&mut self.field);
        self.publish(if all {
            None
        } else {
            Some(ex.extracted.clone())
        });
        ex
    }

    /// Undoes the last edit after the authored ones; `None` when only those are left.
    pub fn undo(&mut self) -> Option<Extraction> {
        if self.edits() <= authored().len() {
            return None;
        }
        let all = self
            .field
            .log()
            .applied()
            .last()
            .is_some_and(|e| e.op == Op::Protect);
        if !self.field.undo() {
            return None;
        }
        let ex = self.full.update(&mut self.field);
        self.publish(if all {
            None
        } else {
            Some(ex.extracted.clone())
        });
        Some(ex)
    }

    /// Another setting: every brick simplified again and published.
    pub fn set_detail(&mut self, detail: Detail) -> Simplification {
        self.detail = detail;
        self.publish(None);
        self.simplification
    }

    /// The products of bricks `keys` (`None`: every brick) at the setting, published as a new
    /// support revision; then the boundary.
    fn publish(&mut self, keys: Option<Vec<BrickKey>>) {
        self.revision += 1;
        let revision = self.revision;
        let shapes = openings(&self.field);
        let keys: Vec<BrickKey> = match keys {
            Some(k) => k,
            None => {
                let mut all: Vec<BrickKey> = self
                    .full
                    .bricks()
                    .keys()
                    .copied()
                    .chain(self.published.keys().copied())
                    .collect();
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        for key in keys {
            let made = self
                .full
                .get(key)
                .map(|p| simplify_brick(key, p, &shapes, SAMPLE, self.detail));
            let cut = made.as_ref().map_or(0, |(_, c)| *c);
            self.cuts.insert(key, cut);
            let channels = self.published.entry(key).or_default();
            channels.revise(revision);
            let mesh = made.as_ref().map(|(p, _)| Arc::new(p.mesh.clone()));
            if matches!(channels.render.offer(revision, mesh), Offer::Staged(_)) {
                let _ = channels.render.commit();
            }
            let _ = channels
                .collision
                .offer(revision, made.map(|(p, _)| Arc::new(p)));
        }
        self.boundary();
    }

    /// The physics step boundary: the staged collision products become active, and the support
    /// is made of the active ones.
    fn boundary(&mut self) {
        let mut bricks: KeyMap<BrickProduct> = KeyMap::default();
        for (key, channels) in self.published.iter_mut() {
            let _ = channels.collision.commit();
            if let Some((_, Some(p))) = channels.collision.active() {
                bricks.insert(*key, (**p).clone());
            }
        }
        self.support = Products::from_bricks(bricks);
        self.simplification = Simplification {
            before: self.full.triangle_count(),
            after: self.support.triangle_count(),
            cut: self.cuts.values().sum(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes(s: &Survey, at: &str) {
        assert!(
            s.walked(),
            "{at}: the walk ended at {:?}, {:?}",
            s.walk.path.last(),
            s.walk.blocked
        );
        assert!(
            s.clearance_as_authored(),
            "{at}: passage {:?}, overhang {:?}",
            s.passage,
            s.overhang
        );
        assert!(
            s.passage_open(),
            "{at}: {} triangles inside, sweep {:?}",
            s.intrusions,
            s.sweep
        );
        assert!(
            s.both_walkable(),
            "{at}: stands {:?}, rests {:?} {:?}",
            s.overhang,
            s.floor_rest,
            s.top_rest
        );
    }

    fn close(a: &[Stand], b: &[Stand]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| {
                (x.floor - y.floor).abs() < 1e-4
                    && (x.ceiling == y.ceiling || (x.ceiling - y.ceiling).abs() < 1e-4)
            })
    }

    #[test]
    fn a_triangle_inside_an_opening_is_found_and_one_on_its_face_is_not() {
        let open = Shape::Box {
            centre: Vec3::ZERO,
            half: Vec3::splat(0.1),
        };
        let inside = [
            Vec3::new(-0.02, -0.02, 0.0),
            Vec3::new(0.02, -0.02, 0.0),
            Vec3::new(0.0, 0.02, 0.0),
        ];
        assert!(intrudes(&inside, &open, KEEP));
        let face = inside.map(|p| p + Vec3::Z * 0.1);
        assert!(!intrudes(&face, &open, KEEP));
        let far = inside.map(|p| p + Vec3::X);
        assert!(!intrudes(&far, &open, KEEP));
        // A large triangle crossing the box with no vertex inside: its middle is deep inside.
        let across = [
            Vec3::new(-0.3, 0.0, -0.3),
            Vec3::new(0.3, 0.0, -0.3),
            Vec3::new(0.0, 0.0, 0.3),
        ];
        assert!(intrudes(&across, &open, KEEP));
        assert_eq!(Detail::Full.next(), Detail::Reduced);
        assert_eq!(Detail::Coarsest.next(), Detail::Full);
        assert!(Detail::Coarsest.error() > Detail::Reduced.error());
    }

    /// The first completion check: walk under the overhang and through the protected passage,
    /// clearance against the authored dimensions, then edit and reopen.
    #[test]
    fn walk_under_the_overhang_and_through_the_protected_passage_then_edit_and_reopen() {
        let mut cave = Cave::carve();
        assert_eq!(cave.edits(), authored().len());
        assert_eq!(cave.products().border_faults(), 0);
        let s = cave.survey();
        passes(&s, "carved");
        // Two surfaces at one horizontal place: the floor under the overhang and its top.
        assert_eq!(s.overhang.len(), 2, "{:?}", s.overhang);
        // The samples' span voxelisation agrees.
        let spans = cave
            .field()
            .walkable(OVERHANG_AT[0], OVERHANG_AT[1], &FIGURE);
        assert_eq!(spans.len(), 2, "{spans:?}");

        // Filling over the passage: being protected, it stays open.
        let ex = cave.apply(fill_passage());
        assert!(!ex.extracted.is_empty(), "the cliff grew");
        assert!(cave.field().distance(PASSAGE_CENTRE) > 0.0);
        passes(&cave.survey(), "filled");
        // The overhang reaches further: two surfaces there too.
        cave.apply(extend_overhang());
        let s = cave.survey();
        passes(&s, "extended");
        let further = product_column(cave.support(), 0.2531, ROUTE_Y);
        assert_eq!(further.len(), 2, "{further:?}");

        // Reopened from the log's text: the same samples, the same survey.
        let text = cave.text();
        let mut reopened = Cave::open(&text).expect("the log reads back");
        assert!(reopened.field().same_samples(cave.field()));
        assert_eq!(reopened.field().log(), cave.field().log());
        let r = reopened.survey();
        passes(&r, "reopened");
        assert!(
            close(&r.overhang, &s.overhang),
            "{:?} {:?}",
            r.overhang,
            s.overhang
        );
        let (a, b) = (r.passage.unwrap_or_default(), s.passage.unwrap_or_default());
        assert!((a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4);
        // Undo after reopening takes back the two edits, never the authored cave.
        assert!(reopened.undo().is_some());
        assert!(reopened.undo().is_some());
        assert!(reopened.undo().is_none());
        assert_eq!(reopened.edits(), authored().len());
        assert!(Cave::open("not a log").is_err());
    }

    /// The second completion check: at the coarsest setting the capsule still passes the
    /// protected passage, and the overhang and the floor beneath it stay walkable.
    #[test]
    fn at_the_coarsest_setting_the_passage_stays_open_and_the_overhang_and_floor_stay_walkable() {
        let mut cave = Cave::carve();
        let full = cave.support().triangle_count();
        let before = cave.revision();
        let s = cave.set_detail(Detail::Coarsest);
        assert_eq!(s.before, full);
        assert!(s.after < full, "{s:?}");
        assert_eq!(cave.detail(), Detail::Coarsest);
        assert!(cave.revision() > before);
        let revision = cave.revision();
        for (key, ch) in &cave.published {
            let (g, _) = ch.collision.active().expect("a collision product in use");
            assert_eq!(g.source, revision, "brick {key:?}");
        }
        passes(&cave.survey(), "coarsest");

        // The full products of the revision before, arriving late, are refused: the simplified
        // support stays in use.
        let keys: Vec<BrickKey> = cave.published.keys().copied().collect();
        let mut refused = 0;
        for key in &keys {
            let late = cave.full.get(*key).map(|p| Arc::new(p.clone()));
            if let Some(ch) = cave.published.get_mut(key)
                && matches!(ch.collision.offer(before, late), Offer::Obsolete { .. })
            {
                refused += 1;
            }
        }
        assert_eq!(refused, keys.len());
        cave.boundary();
        assert_eq!(cave.support().triangle_count(), s.after);

        // An edit at the coarsest setting: still open, still walkable.
        cave.apply(fill_passage());
        passes(&cave.survey(), "filled at the coarsest setting");
        // The reduced setting keeps the passage clear too.
        cave.set_detail(Detail::Reduced);
        let shapes = openings(cave.field());
        assert_eq!(intrusions(cave.support(), &shapes, KEEP), 0);
        assert!(sweep(cave.field(), cave.support()).is_none());
    }
}
