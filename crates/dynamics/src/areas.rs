//! Areas of Influence on the physics thread (`05z` §2–5, R44–R47).
//!
//! An Area is compiled once when it changes: its frame, its shape prepared for tests, R (half
//! its smaller side), its default target, its boxes in the world. The set of Areas keeps a
//! grid over those boxes so that a body finds the few Areas near it, and a table of which
//! Area centres lie inside which shields (immunity needs it for every pull).

pub mod membership;

use crate::geom::{Aabb, Frame, ShapeGeom, V2, add, len, scale, sub};
use lince_wire::{
    AreaId, AreaSpec, Axis, Force, ForceKind, ForceLaw, Immunity, Influence, InfluenceLine, Reach,
    RecordKey, Row,
};

/// Units between two sorted items (R46).
pub const SORT_GAP: f64 = 16.0;
/// Limits of an item's scale (R46).
pub const SCALE_MIN: f64 = 0.05;
pub const SCALE_MAX: f64 = 20.0;
/// Within this distance of its target a pull is zero, so items come to rest (R45).
pub const ZERO_RADIUS: f64 = 0.5;

/// Which effect an Area would have, for the "which items does it affect" rule (R44).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Attract or repel: needs a filter or rules.
    Force,
    Sort,
    Scale,
    Shield,
    Layout,
}

/// What an Area needs to know about a body.
#[derive(Clone, Copy, Debug)]
pub struct Who<'a> {
    pub row: Row,
    pub record: Option<RecordKey>,
    /// Never affected by Areas (R44).
    pub exempt: bool,
    /// The drawn shapes that contain it, sorted by id.
    pub inside: &'a [AreaId],
}

/// One Area, compiled.
#[derive(Clone, Debug)]
pub struct AreaRt {
    pub id: AreaId,
    pub spec: AreaSpec,
    pub frame: Frame,
    pub geom: ShapeGeom,
    /// Half the smaller side of the shape (R45).
    pub r: f64,
    /// Default target in the frame.
    pub target_local: V2,
    pub shape_box: Aabb,
    /// `None`: unlimited.
    pub reach_box: Option<Aabb>,
    /// Bodies whose centre is within reach, sorted.
    pub reach_members: Vec<Row>,
    /// Sorted places, by row (world coordinates).
    pub sort_places: Vec<(Row, V2)>,
    /// The sorted row must be recomputed.
    pub sort_dirty: bool,
    /// Paused by the triggers (repeated crossings): forces stop as well, until resumed (R42).
    pub paused: bool,
}

impl AreaRt {
    pub fn new(id: AreaId, spec: AreaSpec) -> AreaRt {
        let frame = Frame::new(
            spec.centre,
            if spec.angle.is_finite() {
                spec.angle
            } else {
                0.0
            },
        );
        let geom = ShapeGeom::new(&spec.shape);
        let r = geom.half_smaller_side();
        let target_local = geom.default_target();
        let local = geom.bounds();
        let shape_box = local.through(&frame);
        let reach_box = match spec.reach {
            Reach::Unlimited => None,
            Reach::Square { radius } => {
                let h = geom.half_larger_side() + radius.max(0.0);
                Some(
                    Aabb {
                        min: [-h, -h],
                        max: [h, h],
                    }
                    .through(&frame),
                )
            }
            Reach::Shape { radius } => Some(local.grown(radius.max(0.0)).through(&frame)),
        };
        AreaRt {
            id,
            spec,
            frame,
            geom,
            r,
            target_local,
            shape_box,
            reach_box,
            reach_members: Vec::new(),
            sort_places: Vec::new(),
            sort_dirty: true,
            paused: false,
        }
    }

    /// Enabled, not paused by the user nor by the triggers.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.spec.active && !self.paused
    }

    /// Spatial worlds: within the Area's depth of its plane (DECISIONS.md D-14).
    #[inline]
    fn in_depth(&self, z: f64) -> bool {
        (z - self.spec.plane).abs() <= self.spec.depth.max(1.0)
    }

    pub fn contains_flat_card_point(&self, frame: lince_wire::Pose, point: [f64; 3]) -> bool {
        frame.pos[2] == 0.
            && !frame.is_rotated()
            && frame.scale.is_finite()
            && frame.scale > 0.
            && point[2] >= -(self.spec.depth * f64::from(frame.scale)) - 1e-7
            && point[2] <= 1e-7
            && self.in_shape(point, false)
    }

    /// A Kanban volume extends inward from its oriented face. Test the
    /// authored aperture in owner units after undoing the full placement pose.
    pub fn contains_card_point(&self, frame: lince_wire::Pose, point: [f64; 3]) -> bool {
        if !frame.scale.is_finite() || frame.scale <= 0.0 {
            return false;
        }
        let rotation = lince_wire::dynamics::rotation_matrix(frame.rot);
        let delta = std::array::from_fn::<_, 3, _>(|i| point[i] - frame.pos[i]);
        let local = std::array::from_fn(|axis| {
            (0..3).map(|i| delta[i] * rotation[i][axis]).sum::<f64>() / f64::from(frame.scale)
        });
        let epsilon = 1e-7 + 2. * f64::from(f32::EPSILON) * (local[0].abs() + local[1].abs());
        local[2] >= -self.spec.depth - epsilon && local[2] <= epsilon && self.in_shape(local, false)
    }

    /// Is the point inside the drawn shape? (Membership, triggers, scale, immunity.)
    pub fn in_shape(&self, p: [f64; 3], spatial: bool) -> bool {
        let q = [p[0], p[1]];
        self.shape_box.contains(q)
            && (!spatial || self.in_depth(p[2]))
            && self
                .geom
                .inside(self.frame.to_local(q), self.spec.exclude_right_edge)
    }

    /// Is the point within reach? (Forces and sorting.)
    pub fn in_reach(&self, p: [f64; 3], spatial: bool) -> bool {
        let q = [p[0], p[1]];
        match self.spec.reach {
            Reach::Unlimited => true,
            Reach::Square { radius } => {
                let h = self.geom.half_larger_side() + radius.max(0.0);
                let l = self.frame.to_local(q);
                l[0].abs() <= h && l[1].abs() <= h && (!spatial || self.in_depth(p[2]))
            }
            Reach::Shape { radius } => {
                self.reach_box.is_some_and(|b| b.contains(q))
                    && (!spatial || self.in_depth(p[2]))
                    && self.geom.distance(self.frame.to_local(q)) <= radius.max(0.0)
            }
        }
    }

    /// The default target in the world.
    pub fn target(&self) -> V2 {
        self.frame.to_world(self.target_local)
    }

    /// A force's target in the world: its own offset from the centre, or the default target.
    pub fn force_target(&self, f: &Force) -> V2 {
        match f.target {
            Some(off) => self.frame.to_world(off),
            None => self.target(),
        }
    }

    /// The item's sorted place, if it has one.
    pub fn place_of(&self, row: Row) -> Option<V2> {
        self.sort_places
            .binary_search_by_key(&row, |e| e.0)
            .ok()
            .map(|i| self.sort_places[i].1)
    }

    /// Length of an axis-aligned box along the Area's sort axis.
    pub fn length_along_axis(&self, half: V2, axis: Axis) -> f64 {
        let (c, s) = (self.frame.cos.abs(), self.frame.sin.abs());
        match axis {
            Axis::Horizontal => 2.0 * (half[0] * c + half[1] * s),
            Axis::Vertical => 2.0 * (half[0] * s + half[1] * c),
        }
    }

    /// Lays out the sorted row (R46): the items in order along the axis, centred on the
    /// Area's centre, each with its own length and 16 units between; a row longer than the Area
    /// is compressed to the Area's length. The other coordinate is the centre's.
    pub fn set_sort_places(&mut self, items: &mut [SortItem]) {
        self.sort_places.clear();
        self.sort_dirty = false;
        let Some(sort) = self.spec.sort else { return };
        items.sort_by_key(|a| a.key);
        if sort.reversed {
            items.reverse();
        }
        let n = items.len();
        if n == 0 {
            return;
        }
        let total: f64 = items.iter().map(|it| it.len).sum::<f64>() + SORT_GAP * (n - 1) as f64;
        let size = self.geom.bounds().size();
        let area_len = match sort.axis {
            Axis::Horizontal => size[0],
            Axis::Vertical => size[1],
        };
        let k = if total > area_len && total > 0.0 {
            area_len / total
        } else {
            1.0
        };
        let mut cursor = -total * 0.5;
        for it in items.iter() {
            let c = (cursor + it.len * 0.5) * k;
            let local = match sort.axis {
                Axis::Horizontal => [c, 0.0],
                Axis::Vertical => [0.0, c],
            };
            self.sort_places.push((it.row, self.frame.to_world(local)));
            cursor += it.len + SORT_GAP;
        }
        self.sort_places.sort_by_key(|e| e.0);
    }
}

/// One item of a sorted row.
#[derive(Clone, Copy, Debug)]
pub struct SortItem {
    pub row: Row,
    /// The query's order when the Area has a filter, otherwise the Record id; items without a
    /// Record last, by row.
    pub key: (u8, u64, Row),
    pub len: f64,
}

/// Acceleration of one force on a body at `p` toward or away from `target` (R45).
pub fn force_acc(kind: ForceKind, law: ForceLaw, strength: f64, p: V2, target: V2, r: f64) -> V2 {
    let d_vec = sub(target, p);
    let d = len(d_vec);
    if d < ZERO_RADIUS || !strength.is_finite() {
        return [0.0, 0.0];
    }
    let mag = match (kind, law) {
        (ForceKind::Attract, ForceLaw::Simple) => strength * (d / r).min(1.0),
        (ForceKind::Repel, ForceLaw::Simple) => strength,
        (_, ForceLaw::Newtonian) => {
            let q = r / d.max(r);
            strength * q * q
        }
    };
    let toward = scale(d_vec, 1.0 / d);
    match kind {
        ForceKind::Attract => scale(toward, mag),
        ForceKind::Repel => scale(toward, -mag),
    }
}

/// Does the Area affect the body for this effect? (R44.) A body immune to the Area never; one of
/// its members always, as if its selector allowed the body's Record (Workspace stage 021).
pub fn affects(a: &AreaRt, who: &Who, effect: Effect) -> bool {
    if who.exempt || a.spec.immune.binary_search(&who.row).is_ok() {
        return false;
    }
    if a.spec.members.binary_search(&who.row).is_ok() {
        return true;
    }
    match &a.spec.selector {
        Some(set) => who.record.is_some_and(|r| set.contains(r)),
        None => effect != Effect::Force,
    }
}

/// A grid over boxes: which of them may contain a point.
#[derive(Clone, Debug, Default)]
struct Grid {
    origin: V2,
    inv_cell: f64,
    n: [usize; 2],
    cells: Vec<Vec<u16>>,
    /// Unbounded entries: every query returns them.
    always: Vec<u16>,
}

impl Grid {
    fn build(boxes: &[(u16, Option<Aabb>)]) -> Grid {
        let always: Vec<u16> = boxes
            .iter()
            .filter(|e| e.1.is_none())
            .map(|e| e.0)
            .collect();
        let finite: Vec<(u16, Aabb)> = boxes.iter().filter_map(|e| e.1.map(|b| (e.0, b))).collect();
        let Some(union) = finite.iter().map(|e| e.1).reduce(|a, b| a.union(&b)) else {
            return Grid {
                always,
                ..Grid::default()
            };
        };
        let size = union.size();
        let k = (((finite.len() as f64).sqrt().ceil() as usize) * 2).clamp(1, 32);
        let cell = (size[0].max(size[1]) / k as f64).max(1.0);
        let n = [
            ((size[0] / cell).ceil() as usize).clamp(1, 32),
            ((size[1] / cell).ceil() as usize).clamp(1, 32),
        ];
        let mut g = Grid {
            origin: union.min,
            inv_cell: 1.0 / cell,
            n,
            cells: vec![Vec::new(); n[0] * n[1]],
            always,
        };
        for (i, b) in finite {
            let lo = g.cell_of(b.min);
            let hi = g.cell_of(b.max);
            for cy in lo[1]..=hi[1] {
                for cx in lo[0]..=hi[0] {
                    g.cells[cy * n[0] + cx].push(i);
                }
            }
        }
        g
    }

    /// Cell of a point, clamped to the grid.
    fn cell_of(&self, p: V2) -> [usize; 2] {
        let f = |v: f64, o: f64, n: usize| {
            (((v - o) * self.inv_cell).floor().max(0.0) as usize).min(n - 1)
        };
        [
            f(p[0], self.origin[0], self.n[0]),
            f(p[1], self.origin[1], self.n[1]),
        ]
    }

    /// Candidates for `p`, ascending.
    fn query(&self, p: V2, out: &mut Vec<u16>) {
        out.clear();
        let mut cell: &[u16] = &[];
        if !self.cells.is_empty() {
            let fx = (p[0] - self.origin[0]) * self.inv_cell;
            let fy = (p[1] - self.origin[1]) * self.inv_cell;
            if fx >= 0.0 && fy >= 0.0 && (fx as usize) < self.n[0] && (fy as usize) < self.n[1] {
                cell = &self.cells[fy as usize * self.n[0] + fx as usize];
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < self.always.len() || j < cell.len() {
            match (self.always.get(i), cell.get(j)) {
                (Some(&a), Some(&b)) if a < b => {
                    out.push(a);
                    i += 1;
                }
                (Some(&a), Some(&b)) if a == b => {
                    out.push(a);
                    i += 1;
                    j += 1;
                }
                (_, Some(&b)) => {
                    out.push(b);
                    j += 1;
                }
                (Some(&a), None) => {
                    out.push(a);
                    i += 1;
                }
                (None, None) => break,
            }
        }
    }
}

/// The Areas of one world.
#[derive(Clone, Debug, Default)]
pub struct Areas {
    /// Sorted by id.
    pub list: Vec<AreaRt>,
    /// Indices of Areas with an immunity mode.
    shields: Vec<usize>,
    /// `centre_in[s · n + a]`: Area a's centre lies inside Area s's drawn shape.
    centre_in: Vec<bool>,
    shape_grid: Grid,
    reach_grid: Grid,
}

impl Areas {
    pub fn index(&self, id: AreaId) -> Option<usize> {
        self.list.binary_search_by_key(&id, |a| a.id).ok()
    }

    pub fn get(&self, id: AreaId) -> Option<&AreaRt> {
        self.index(id).map(|i| &self.list[i])
    }

    pub fn get_mut(&mut self, id: AreaId) -> Option<&mut AreaRt> {
        self.index(id).map(move |i| &mut self.list[i])
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Adds or replaces an Area. Returns the previous spec. The member lists are kept; the
    /// caller re-evaluates membership.
    pub fn upsert(&mut self, id: AreaId, spec: AreaSpec) -> Option<AreaSpec> {
        let old = match self.list.binary_search_by_key(&id, |a| a.id) {
            Ok(i) => {
                let mut rt = AreaRt::new(id, spec);
                rt.reach_members = std::mem::take(&mut self.list[i].reach_members);
                rt.paused = self.list[i].paused;
                let old = std::mem::replace(&mut self.list[i], rt);
                Some(old.spec)
            }
            Err(i) => {
                self.list.insert(i, AreaRt::new(id, spec));
                None
            }
        };
        self.rebuild();
        old
    }

    pub fn remove(&mut self, id: AreaId) -> Option<AreaRt> {
        let i = self.index(id)?;
        let a = self.list.remove(i);
        self.rebuild();
        Some(a)
    }

    fn rebuild(&mut self) {
        let n = self.list.len();
        let shape: Vec<(u16, Option<Aabb>)> = self
            .list
            .iter()
            .enumerate()
            .map(|(i, a)| (i as u16, Some(a.shape_box)))
            .collect();
        let reach: Vec<(u16, Option<Aabb>)> = self
            .list
            .iter()
            .enumerate()
            .map(|(i, a)| (i as u16, a.reach_box))
            .collect();
        self.shape_grid = Grid::build(&shape);
        self.reach_grid = Grid::build(&reach);
        self.shields = (0..n)
            .filter(|&i| self.list[i].spec.immunity != Immunity::None)
            .collect();
        self.centre_in = vec![false; n * n];
        for &s in &self.shields {
            for a in 0..n {
                let c = self.list[a].spec.centre;
                self.centre_in[s * n + a] = self.list[s].in_shape([c[0], c[1], 0.0], false);
            }
        }
    }

    /// The drawn shapes that contain `p` and the Areas whose reach does, both sorted by id.
    pub fn membership(
        &self,
        p: [f64; 3],
        spatial: bool,
        inside: &mut Vec<AreaId>,
        reach: &mut Vec<AreaId>,
        scratch: &mut Vec<u16>,
    ) {
        inside.clear();
        reach.clear();
        let q = [p[0], p[1]];
        self.shape_grid.query(q, scratch);
        for &i in scratch.iter() {
            let a = &self.list[i as usize];
            if a.in_shape(p, spatial) {
                inside.push(a.id);
            }
        }
        self.reach_grid.query(q, scratch);
        for &i in scratch.iter() {
            let a = &self.list[i as usize];
            if a.in_reach(p, spatial) {
                reach.push(a.id);
            }
        }
    }

    /// The shield that stops Area `ai`'s effect on the body, if any (R47). `forces`: the effect
    /// is a force (containment stops forces only).
    pub fn shield_of(&self, ai: usize, who: &Who, forces: bool) -> Option<AreaId> {
        let n = self.list.len();
        for &s in &self.shields {
            if s == ai {
                continue;
            }
            let sh = &self.list[s];
            if !sh.is_active() || !affects(sh, who, Effect::Shield) {
                continue;
            }
            let item_in = who.inside.binary_search(&sh.id).is_ok();
            let centre_in = self.centre_in[s * n + ai];
            let stop = match sh.spec.immunity {
                Immunity::None => false,
                Immunity::External => item_in && !centre_in,
                Immunity::Internal => item_in && centre_in,
                Immunity::All => item_in,
                Immunity::Containment => forces && centre_in && !item_in,
                Immunity::Isolation => item_in != centre_in,
            };
            if stop {
                return Some(sh.id);
            }
        }
        None
    }

    /// The body's scale: the product of the factors of the active Areas whose drawn shape
    /// contains it, that affect it and do not shield it, within 0.05–20 (R46).
    pub fn scale_of(&self, who: &Who, rules_paused: bool) -> f64 {
        if who.exempt || rules_paused {
            return 1.0;
        }
        let mut s = 1.0;
        for id in who.inside {
            let Some(ai) = self.index(*id) else { continue };
            let a = &self.list[ai];
            let f = a.spec.scale;
            if !a.is_active() || f == 1.0 || !f.is_finite() || f <= 0.0 {
                continue;
            }
            if affects(a, who, Effect::Scale) && self.shield_of(ai, who, false).is_none() {
                s *= f;
            }
        }
        s.clamp(SCALE_MIN, SCALE_MAX)
    }

    /// Physical fields use the drawn membership even when layout reach is unlimited.
    pub fn physical_acc(&self, who: &Who, ids: &[AreaId]) -> V2 {
        let mut total = [0.0; 2];
        for id in ids {
            let Some(ai) = self.index(*id) else { continue };
            let area = &self.list[ai];
            let Some(field) = area.spec.acceleration else {
                continue;
            };
            if area.is_active()
                && who.inside.binary_search(id).is_ok()
                && affects(area, who, Effect::Force)
                && self.shield_of(ai, who, true).is_none()
            {
                total = add(
                    total,
                    area.frame
                        .dir_to_world(field.local_units_per_second_squared()),
                );
            }
        }
        total
    }

    /// Acceleration of the Areas' forces and sorting on a body at `p`, from the Areas whose
    /// reach contains it (`reach`, sorted), in id order (`05z` §3).
    pub fn area_acc(&self, who: &Who, reach: &[AreaId], p: V2, rules_paused: bool) -> V2 {
        let mut acc = [0.0, 0.0];
        if who.exempt || rules_paused {
            return acc;
        }
        for id in reach {
            let Some(ai) = self.index(*id) else { continue };
            let a = &self.list[ai];
            if !a.is_active() || (a.spec.forces.is_empty() && a.spec.sort.is_none()) {
                continue;
            }
            let place = match a.spec.sort {
                Some(_)
                    if affects(a, who, Effect::Sort)
                        && self.shield_of(ai, who, false).is_none() =>
                {
                    a.place_of(who.row)
                }
                _ => None,
            };
            if !a.spec.forces.is_empty()
                && affects(a, who, Effect::Force)
                && self.shield_of(ai, who, true).is_none()
            {
                for f in &a.spec.forces {
                    let target = match (f.kind, f.law, place) {
                        (ForceKind::Attract, ForceLaw::Simple, Some(pl)) => pl,
                        _ => a.force_target(f),
                    };
                    acc = add(acc, force_acc(f.kind, f.law, f.strength, p, target, a.r));
                }
            }
            if let (Some(pl), Some(sort)) = (place, a.spec.sort) {
                acc = add(
                    acc,
                    force_acc(
                        ForceKind::Attract,
                        ForceLaw::Simple,
                        sort.strength,
                        p,
                        pl,
                        a.r,
                    ),
                );
            }
        }
        acc
    }

    /// The influence report of one body (`05z` §3): per Area, in the product's order of checks.
    pub fn explain(
        &self,
        who: &Who,
        p: [f64; 3],
        spatial: bool,
        rules_paused: bool,
    ) -> Vec<InfluenceLine> {
        self.list
            .iter()
            .enumerate()
            .map(|(ai, a)| {
                let inside = who.inside.binary_search(&a.id).is_ok();
                let influence = if who.exempt {
                    Influence::Exempt
                } else if !a.is_active() || rules_paused {
                    Influence::Inactive
                } else if a.spec.immune.binary_search(&who.row).is_ok() {
                    Influence::Immune { shield: a.id }
                } else if let Some(shield) = self.shield_of(ai, who, true) {
                    Influence::Immune { shield }
                } else if !a.in_reach(p, spatial) {
                    Influence::OutOfReach
                } else {
                    let any = a.spec.members.binary_search(&who.row).is_ok()
                        || match &a.spec.selector {
                            Some(set) => who.record.is_some_and(|r| set.contains(r)),
                            None => {
                                a.spec.sort.is_some()
                                    || a.spec.scale != 1.0
                                    || a.spec.graph.is_some()
                                    || a.spec.immunity != Immunity::None
                            }
                        };
                    if any {
                        Influence::Active
                    } else {
                        Influence::NoMatch
                    }
                };
                InfluenceLine {
                    area: a.id,
                    influence,
                    inside,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::{RecordSet, Shape, Sort};
    use std::sync::Arc;

    fn who(inside: &[AreaId], record: Option<RecordKey>) -> Who<'_> {
        Who {
            row: 1,
            record,
            exempt: false,
            inside,
        }
    }

    fn attract(law: ForceLaw) -> Force {
        Force {
            kind: ForceKind::Attract,
            law,
            strength: 500.0,
            target: None,
        }
    }

    #[test]
    fn force_laws_match_the_table_of_05z() {
        let r = 200.0;
        let at = |d: f64, law| {
            len(force_acc(
                ForceKind::Attract,
                law,
                500.0,
                [d, 0.0],
                [0.0, 0.0],
                r,
            ))
        };
        assert!((at(50.0, ForceLaw::Simple) - 125.0).abs() < 1e-9);
        assert!((at(200.0, ForceLaw::Simple) - 500.0).abs() < 1e-9);
        assert!((at(800.0, ForceLaw::Simple) - 500.0).abs() < 1e-9);
        assert!((at(50.0, ForceLaw::Newtonian) - 500.0).abs() < 1e-9);
        assert!((at(400.0, ForceLaw::Newtonian) - 125.0).abs() < 1e-9);
        assert!((at(800.0, ForceLaw::Newtonian) - 31.25).abs() < 1e-9);
        assert_eq!(at(0.4, ForceLaw::Simple), 0.0, "nothing within half a unit");
        let a = force_acc(
            ForceKind::Attract,
            ForceLaw::Simple,
            500.0,
            [300.0, 0.0],
            [0.0, 0.0],
            r,
        );
        assert!(a[0] < 0.0);
        let rep = force_acc(
            ForceKind::Repel,
            ForceLaw::Simple,
            500.0,
            [10.0, 0.0],
            [0.0, 0.0],
            r,
        );
        assert!((rep[0] - 500.0).abs() < 1e-9);
    }

    #[test]
    fn an_area_with_neither_filter_nor_rules_attracts_nothing_but_sorts_and_scales_everything() {
        let mut spec = AreaSpec::rect([0.0, 0.0], [200.0, 200.0]);
        spec.forces.push(attract(ForceLaw::Simple));
        let a = AreaRt::new(1, spec.clone());
        let w = who(&[], None);
        assert!(!affects(&a, &w, Effect::Force));
        assert!(
            affects(&a, &w, Effect::Sort)
                && affects(&a, &w, Effect::Scale)
                && affects(&a, &w, Effect::Shield)
        );
        spec.selector = Some(Arc::new(RecordSet::from_query_order([7])));
        let a = AreaRt::new(1, spec);
        assert!(affects(&a, &who(&[], Some(7)), Effect::Force));
        assert!(!affects(&a, &who(&[], Some(8)), Effect::Force));
        assert!(
            !affects(&a, &who(&[], Some(8)), Effect::Scale),
            "with a filter, only matching Records"
        );
        let ex = Who {
            row: 1,
            record: Some(7),
            exempt: true,
            inside: &[],
        };
        assert!(
            !affects(&a, &ex, Effect::Sort),
            "exempt items are never affected"
        );
    }

    /// Workspace stage 021: a member is affected with or without a Record the filter allows; an
    /// immune body never, whatever the filter or the members say; with neither list the old rule
    /// stands.
    #[test]
    fn members_are_affected_and_immune_bodies_never() {
        let mut spec = AreaSpec::rect([0.0, 0.0], [200.0, 200.0]);
        spec.forces.push(attract(ForceLaw::Simple));
        spec.selector = Some(Arc::new(RecordSet::from_query_order([7, 8])));
        let body = |row: Row, record: Option<RecordKey>| Who {
            row,
            record,
            exempt: false,
            inside: &[],
        };
        let a = AreaRt::new(1, spec.clone());
        assert!(affects(&a, &body(1, Some(7)), Effect::Force));
        assert!(affects(&a, &body(2, Some(8)), Effect::Force));
        assert!(!affects(&a, &body(3, None), Effect::Force));
        spec.members = Arc::from(vec![3, 5]);
        spec.immune = Arc::from(vec![2, 5]);
        let a = AreaRt::new(1, spec);
        assert!(
            affects(&a, &body(1, Some(7)), Effect::Force),
            "the filter still takes its Records"
        );
        for effect in [Effect::Force, Effect::Sort, Effect::Scale, Effect::Shield] {
            assert!(
                !affects(&a, &body(2, Some(8)), effect),
                "an immune body, though the filter allows its Record"
            );
            assert!(
                affects(&a, &body(3, None), effect),
                "a member with no Record"
            );
            assert!(
                !affects(&a, &body(5, None), effect),
                "immunity wins over membership"
            );
        }
    }

    #[test]
    fn reach_square_and_following_the_shape() {
        let mut spec = AreaSpec::rect([0.0, 0.0], [100.0, 50.0]);
        spec.reach = Reach::Square { radius: 50.0 };
        let a = AreaRt::new(1, spec.clone());
        assert!(a.in_reach([140.0, 140.0, 0.0], false));
        assert!(!a.in_reach([160.0, 0.0, 0.0], false));
        spec.reach = Reach::Shape { radius: 50.0 };
        let a = AreaRt::new(1, spec);
        assert!(a.in_reach([0.0, 95.0, 0.0], false));
        assert!(!a.in_reach([0.0, 105.0, 0.0], false));
        assert!(
            !a.in_reach([140.0, 90.0, 0.0], false),
            "the grown shape has round corners"
        );
        assert!(
            !a.in_shape([0.0, 95.0, 0.0], false),
            "membership is the drawn shape, never the reach"
        );
    }

    #[test]
    fn immunity_modes() {
        let mut areas = Areas::default();
        let mut s = AreaSpec::rect([0.0, 0.0], [100.0, 100.0]);
        areas.upsert(2, AreaSpec::rect([1_000.0, 0.0], [50.0, 50.0]));
        areas.upsert(3, AreaSpec::rect([10.0, 0.0], [20.0, 20.0]));
        let outside_a = areas.index(2).unwrap();
        let cases = [
            (Immunity::External, true, false, true),
            (Immunity::External, false, false, false),
            (Immunity::Internal, true, true, true),
            (Immunity::Internal, true, false, false),
            (Immunity::All, true, false, true),
            (Immunity::All, false, false, false),
            (Immunity::Containment, false, true, true),
            (Immunity::Containment, true, true, false),
            (Immunity::Isolation, true, false, true),
            (Immunity::Isolation, false, true, true),
            (Immunity::Isolation, true, true, false),
        ];
        for (mode, item_in, centre_in, stopped) in cases {
            s.immunity = mode;
            areas.upsert(1, s.clone());
            let ai = if centre_in {
                areas.index(3).unwrap()
            } else {
                areas.index(2).unwrap()
            };
            let inside: Vec<AreaId> = if item_in { vec![1] } else { vec![] };
            let got = areas.shield_of(ai, &who(&inside, None), true);
            assert_eq!(
                got.is_some(),
                stopped,
                "{mode:?} item_in={item_in} centre_in={centre_in}"
            );
        }
        s.immunity = Immunity::Containment;
        areas.upsert(1, s);
        let ai = areas.index(3).unwrap();
        assert!(areas.shield_of(ai, &who(&[], None), true).is_some());
        assert!(areas.shield_of(ai, &who(&[], None), false).is_none());
        let _ = outside_a;
    }

    #[test]
    fn scales_multiply_within_limits() {
        let mut areas = Areas::default();
        let mut a = AreaSpec::rect([0.0, 0.0], [100.0, 100.0]);
        a.scale = 0.6;
        areas.upsert(1, a.clone());
        a.scale = 0.5;
        areas.upsert(2, a.clone());
        assert!((areas.scale_of(&who(&[1, 2], None), false) - 0.3).abs() < 1e-12);
        assert_eq!(
            areas.scale_of(&who(&[1, 2], None), true),
            1.0,
            "rules paused"
        );
        a.scale = 0.01;
        areas.upsert(3, a);
        assert_eq!(areas.scale_of(&who(&[3], None), false), SCALE_MIN);
    }

    #[test]
    fn sorted_places_match_the_example_of_05z() {
        let mut spec = AreaSpec::rect([0.0, 0.0], [600.0, 200.0]);
        spec.sort = Some(Sort {
            axis: Axis::Horizontal,
            reversed: false,
            strength: 100.0,
        });
        let mut a = AreaRt::new(1, spec);
        let mut three: Vec<SortItem> = (0..3)
            .map(|i| SortItem {
                row: i,
                key: (0, i as u64, i),
                len: 320.0,
            })
            .collect();
        a.set_sort_places(&mut three);
        let xs: Vec<f64> = (0..3).map(|r| a.place_of(r).unwrap()[0]).collect();
        assert_eq!(xs, vec![-336.0, 0.0, 336.0]);
        let mut five: Vec<SortItem> = (0..5)
            .map(|i| SortItem {
                row: i,
                key: (0, i as u64, i),
                len: 320.0,
            })
            .collect();
        a.set_sort_places(&mut five);
        let xs: Vec<f64> = (0..5).map(|r| a.place_of(r).unwrap()[0].round()).collect();
        assert_eq!(xs, vec![-485.0, -242.0, 0.0, 242.0, 485.0]);
    }

    #[test]
    fn membership_through_the_grid_matches_a_full_scan() {
        let mut areas = Areas::default();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 11) as f64) / ((1u64 << 53) as f64)
        };
        for id in 0..40 {
            let mut s = AreaSpec::rect(
                [rnd() * 10_000.0, rnd() * 10_000.0],
                [50.0 + rnd() * 800.0, 50.0 + rnd() * 800.0],
            );
            s.angle = rnd() * 3.0;
            if id % 3 == 0 {
                s.shape = Shape::Ellipse {
                    half: [100.0 + rnd() * 500.0, 100.0 + rnd() * 500.0],
                };
            }
            s.reach = match id % 4 {
                0 => Reach::Unlimited,
                1 => Reach::Square {
                    radius: rnd() * 400.0,
                },
                _ => Reach::Shape {
                    radius: rnd() * 400.0,
                },
            };
            areas.upsert(id, s);
        }
        let (mut inside, mut reach, mut scratch) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..2_000 {
            let p = [rnd() * 12_000.0 - 1_000.0, rnd() * 12_000.0 - 1_000.0, 0.0];
            areas.membership(p, false, &mut inside, &mut reach, &mut scratch);
            let full_in: Vec<AreaId> = areas
                .list
                .iter()
                .filter(|a| a.in_shape(p, false))
                .map(|a| a.id)
                .collect();
            let full_reach: Vec<AreaId> = areas
                .list
                .iter()
                .filter(|a| a.in_reach(p, false))
                .map(|a| a.id)
                .collect();
            assert_eq!(inside, full_in);
            assert_eq!(reach, full_reach);
        }
    }

    #[test]
    fn the_report_matches_explicit_members_and_immunity() {
        let mut areas = Areas::default();
        let mut spec = AreaSpec::rect([0.0, 0.0], [100.0, 100.0]);
        spec.forces.push(attract(ForceLaw::Simple));
        spec.members = Arc::from(vec![1]);
        areas.upsert(1, spec.clone());
        let subject = who(&[1], None);
        let report = areas.explain(&subject, [0.0; 3], false, false);
        assert_eq!(report[0].influence, Influence::Active);
        spec.immune = Arc::from(vec![1]);
        areas.upsert(1, spec);
        let report = areas.explain(&subject, [0.0; 3], false, false);
        assert_eq!(report[0].influence, Influence::Immune { shield: 1 });
    }

    #[test]
    fn the_report_follows_the_order_of_checks() {
        let mut areas = Areas::default();
        let mut force_only = AreaSpec::rect([0.0, 0.0], [100.0, 100.0]);
        force_only.forces.push(attract(ForceLaw::Simple));
        areas.upsert(1, force_only.clone());
        let mut paused = force_only.clone();
        paused.active = false;
        areas.upsert(2, paused);
        let mut far = force_only.clone();
        far.centre = [5_000.0, 0.0];
        far.reach = Reach::Shape { radius: 10.0 };
        far.scale = 0.5;
        areas.upsert(3, far);
        let lines = areas.explain(&who(&[1], None), [0.0, 0.0, 0.0], false, false);
        assert_eq!(
            lines[0].influence,
            Influence::NoMatch,
            "forces need a filter or rules"
        );
        assert!(lines[0].inside);
        assert_eq!(lines[1].influence, Influence::Inactive);
        assert_eq!(lines[2].influence, Influence::OutOfReach);
    }
}
