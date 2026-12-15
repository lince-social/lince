//! Data-defined layouts and stock assignments. The existing one-room solver
//! supplies a specialized structural study. Here arbitrary assemblies, garden
//! beds and repairs use the same live inventory and branch transactions.
use super::{
    Change, Component, Digest, Geometry, Origin, Part, StockRef, Terrain, World, digest, identity,
    label,
};
use crate::geist::site::stock::{Boundary, Lot, Portion, Product, allocate};
use lince_world::site::{HeightGrid, SunHours, Water};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Billet {
    pub lot: u64,
    pub revision: Digest,
    pub section_mm: [u32; 2],
    pub length_mm: u32,
    pub allowance_mm: u32,
    pub defects_mm: Vec<[u32; 2]>,
    pub grade: u16,
}

/// Permission to dismantle a specific, weighed occurrence for this drawing.
/// The solver reads its dimensions and stock identity from the live design.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartBillet {
    pub part: u64,
    pub revision: u64,
    pub axis: usize,
    pub allowance_mm: u32,
    pub defects_mm: Vec<[u32; 2]>,
    pub grade: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartBrief {
    /// The ordinary stock list may still offer loose, weighed alternatives.
    pub brief: Brief,
    pub donors: Vec<PartBillet>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub id: u64,
    pub name: String,
    /// Local lower corner in the drawing's frame.
    pub offset_mm: [u32; 3],
    pub size_mm: [u32; 3],
    pub axis: usize,
    pub component: Component,
    pub grade: u16,
    pub after: BTreeSet<u64>,
}

impl Element {
    fn fits(&self, b: &Billet, offset: u32, brief: &Brief) -> Option<u32> {
        if self.grade > b.grade || self.axis > 2 {
            return None;
        }
        let section = [
            self.size_mm[(self.axis + 1) % 3],
            self.size_mm[(self.axis + 2) % 3],
        ];
        if section != b.section_mm && [section[1], section[0]] != b.section_mm {
            return None;
        }
        let mut start = if offset == 0 {
            brief.trim_mm.checked_add(brief.kerf_mm)?
        } else {
            offset
        };
        // Skip only the obstructed prefix. Material skipped before the
        // first clean interval and the extra separation cut are posted
        // separately, including when defects overlap or arrive unsorted.
        let limit = b.length_mm.checked_sub(b.allowance_mm)?;
        loop {
            let end = start.checked_add(self.size_mm[self.axis])?;
            let next = end.checked_add(brief.kerf_mm)?;
            if next > limit {
                return None;
            }
            let Some(blocked) = b
                .defects_mm
                .iter()
                .filter_map(|&[a, z]| (a < end && z > start).then_some(z))
                .max()
            else {
                return Some(next);
            };
            start = blocked.checked_add(brief.kerf_mm)?;
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bed {
    pub min_hours: f64,
    pub latitude: f64,
    pub longitude: f64,
    pub day_jd: f64,
    pub samples: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    pub name: String,
    /// A nonempty drawing in grid cells. Empty candidate_sites requests a
    /// bounded search over the current terrain, not a preselected fixture.
    pub footprint: [usize; 2],
    pub candidate_sites: Vec<[usize; 2]>,
    pub rotate: bool,
    pub elements: Vec<Element>,
    pub bed: Option<Bed>,
    pub stock: Vec<Billet>,
    pub max_rise_m: f64,
    pub max_ponding_m: f64,
    pub max_nodes: usize,
    pub max_alternatives: usize,
    pub kerf_mm: u32,
    pub trim_mm: u32,
    pub holder: u64,
    pub destination: u64,
    pub residue: u64,
    pub at_s: u64,
    pub transaction: u64,
    pub access_from: Option<[usize; 2]>,
    pub carry_g: Option<u64>,
    /// Pin an offered choice after reviewing the alternatives. A changed
    /// assignment, measurement or stock balance requires another preview.
    pub select: Option<Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    pub element: u64,
    pub from: u64,
    pub start_mm: u32,
    pub end_mm: u32,
    pub product: u64,
    pub after: BTreeSet<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub choice: Digest,
    pub cell: [usize; 2],
    pub rotated: bool,
    pub access: Vec<[usize; 2]>,
    pub rise_m: f64,
    pub ponding_m: f64,
    pub hours: Option<f64>,
    pub cuts: Vec<Cut>,
    pub edit: Geometry,
    pub change: Option<Change>,
    pub residue_g: u64,
    pub haul_g_m: f64,
    pub assumptions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternatives {
    pub candidates: Vec<Layout>,
    pub rejected: Vec<String>,
    pub examined: usize,
    pub exhausted: bool,
    pub installed: Option<Digest>,
}

impl Brief {
    fn validate(
        &self,
        world: &World,
        terrain: &Terrain,
        donors: &BTreeMap<u64, (u64, u64)>,
    ) -> Result<(), String> {
        if !label(&self.name)
            || self.footprint.contains(&0)
            || self.footprint.iter().any(|n| *n > 4096)
            || self.footprint[0] * self.footprint[1] > 65536
            || self.candidate_sites.len() > 65536
            || self.elements.len() > 128
            || self.stock.len() > 512
            || (self.elements.is_empty() && self.bed.is_none())
            || !(0.0..=1e4).contains(&self.max_rise_m)
            || !(0.0..=1e4).contains(&self.max_ponding_m)
            || !(1..=100000).contains(&self.max_nodes)
            || !(1..=32).contains(&self.max_alternatives)
            || self.carry_g == Some(0)
            || self.transaction == 0
            || self.holder == 0
        {
            return Err("invalid drawing, work limit or material assignment".into());
        }
        if let Some(b) = &self.bed
            && (!(0.0..=24.).contains(&b.min_hours) || !(1..=1440).contains(&b.samples))
        {
            return Err("invalid garden exposure requirement".into());
        }
        let mut seen = BTreeSet::new();
        if !self.elements.is_empty() {
            let ledger = world.ledger.as_ref().ok_or("no surveyed stock available")?;
            if self.kerf_mm == 0 || self.at_s < ledger.time_s() {
                return Err("invalid cut sequence or clock".into());
            }
            let installed: BTreeSet<_> = world
                .parts
                .values()
                .filter_map(|p| p.stock.map(|s| s.lot))
                .collect();
            for b in &self.stock {
                let lot = ledger.lot(b.lot).ok_or("stock has been spent")?;
                if !seen.insert(b.lot)
                    || digest(lot)? != b.revision
                    || lot.grams.len() != 1
                    || b.length_mm == 0
                    || b.section_mm.contains(&0)
                    || b.allowance_mm > b.length_mm
                    || b.defects_mm.len() > 64
                    || b.defects_mm.iter().any(|[a, z]| a >= z || *z > b.length_mm)
                    || (installed.contains(&b.lot) && !donors.contains_key(&b.lot))
                {
                    return Err(format!("unavailable or stale stock {}", b.lot));
                }
                let volume =
                    b.length_mm as f64 * b.section_mm[0] as f64 * b.section_mm[1] as f64 * 1e-9;
                world.measured_volume(lot, volume)?;
            }
        }
        seen.clear();
        for e in &self.elements {
            if e.axis > 2
                || !label(&e.name)
                || e.id == 0
                || !seen.insert(e.id)
                || e.size_mm.contains(&0)
                || !e.after.is_subset(&seen)
                || e.after.contains(&e.id)
                || (0..2).any(|i| {
                    e.offset_mm[i] as f64 + e.size_mm[i] as f64
                        > self.footprint[i] as f64 * 1000. * terrain.cell_m + 1e-8
                })
            {
                return Err(format!(
                    "invalid or unsupported installation order at {}",
                    e.name
                ));
            }
        }
        Ok(())
    }
}

struct Search<'a> {
    brief: &'a Brief,
    order: Vec<usize>,
    eligible: Vec<Vec<usize>>,
    used: Vec<u32>,
    chosen: Vec<(usize, usize, u32)>,
    nodes: usize,
    limit: usize,
    stop: &'a dyn Fn() -> bool,
}

impl Search<'_> {
    fn assign(&mut self) -> Result<bool, String> {
        if (self.stop)() {
            return Err("planning cancelled".into());
        }
        let i = self.chosen.len();
        if i == self.order.len() {
            return Ok(true);
        }
        let index = self.order[i];
        let e = &self.brief.elements[index];
        for j in 0..self.eligible[index].len() {
            if self.nodes >= self.limit {
                return Ok(false);
            }
            self.nodes += 1;
            let b = self.eligible[index][j];
            let offset = self.used[b];
            if let Some(next) = e.fits(&self.brief.stock[b], offset, self.brief) {
                self.used[b] = next;
                self.chosen.push((index, b, next));
                if self.assign()? {
                    return Ok(true);
                }
                self.chosen.pop();
                self.used[b] = offset;
            }
        }
        Ok(false)
    }
}

fn stock(
    world: &World,
    brief: &Brief,
    report: &mut Alternatives,
    cuts: &mut Vec<Cut>,
    stop: &dyn Fn() -> bool,
) -> Result<Option<Change>, String> {
    if brief.elements.is_empty() {
        return Ok(None);
    }
    let ledger = world.ledger.as_ref().ok_or("missing stock")?;
    let mut order: Vec<_> = (0..brief.elements.len()).collect();
    order.sort_by_key(|&i| {
        let e = &brief.elements[i];
        (std::cmp::Reverse(e.size_mm[e.axis]), e.id)
    });
    // Each billet is consumed in full. Any live hold excludes it, so read
    // outstanding reservations once, independent of drawing size.
    let held: BTreeSet<_> = ledger
        .pending()
        .flat_map(|c| c.inputs.iter().map(|p| p.lot))
        .collect();
    let mut by_material = BTreeMap::<Component, Vec<usize>>::new();
    for (i, b) in brief.stock.iter().enumerate() {
        let lot = ledger.lot(b.lot).ok_or("missing stock")?;
        let (&component, &g) = lot.grams.first_key_value().ok_or("empty stock")?;
        if !held.contains(&b.lot)
            && ledger
                .location(lot.at)
                .is_some_and(|l| l.custodian == brief.holder)
            && brief.carry_g.is_none_or(|v| v >= g)
        {
            by_material.entry(component).or_default().push(i);
        }
    }
    for list in by_material.values_mut() {
        list.sort_by_key(|&i| (brief.stock[i].length_mm, brief.stock[i].lot));
    }
    let eligible = brief
        .elements
        .iter()
        .map(|e| by_material.get(&e.component).cloned().unwrap_or_default())
        .collect();
    let mut search = Search {
        brief,
        order,
        eligible,
        used: vec![0; brief.stock.len()],
        chosen: Vec::new(),
        nodes: 0,
        limit: brief.max_nodes,
        stop,
    };
    let found = search.assign()?;
    report.examined = search.nodes;
    if !found {
        report.exhausted = search.nodes >= search.limit;
        report.rejected.push(if report.exhausted{"Stock search budget exhausted"}else{
            "No continuous stock assignment fits the measured sections, allowances, defects and carrying limit"
        }.into());
        return Ok(None);
    }
    let mut groups = BTreeMap::<usize, Vec<(usize, u32)>>::new();
    for (index, b, end) in search.chosen {
        groups.entry(b).or_default().push((index, end));
    }
    let mut products = Vec::new();
    for (b, group) in groups {
        let billet = &brief.stock[b];
        let origin = ledger.lot(billet.lot).ok_or("stock disappeared")?;
        let (&component, &total) = origin.grams.first_key_value().ok_or("empty stock")?;
        let mut pieces = Vec::new();
        let leftover = billet.length_mm - search.used[b];
        let mut cursor = brief
            .trim_mm
            .checked_add(brief.kerf_mm)
            .ok_or("trim overflow")?;
        let mut excluded = 0u64;
        let mut extra_cuts = 0u64;
        for (index, end) in group {
            let e = &brief.elements[index];
            let key = identity(&("element", brief.transaction, e.id))?;
            let finish = end - brief.kerf_mm;
            let start = finish - e.size_mm[e.axis];
            if start > cursor {
                excluded += u64::from(
                    (start - cursor)
                        .checked_sub(brief.kerf_mm)
                        .ok_or("defect kerf mismatch")?,
                );
                extra_cuts += 1;
            }
            cursor = end;
            cuts.push(Cut {
                element: e.id,
                from: billet.lot,
                start_mm: start,
                end_mm: finish,
                product: key,
                after: e.after.clone(),
            });
            pieces.push((
                key,
                e.name.clone(),
                brief.destination,
                u64::from(e.size_mm[e.axis]),
            ));
        }
        let kerf = u64::from(brief.kerf_mm) * (pieces.len() as u64 + 1 + extra_cuts);
        for (name, length) in [
            ("trim", u64::from(brief.trim_mm)),
            ("kerf", kerf),
            ("excluded segment", excluded),
            ("offcut", u64::from(leftover)),
        ] {
            if length == 0 {
                continue;
            }
            let key = identity(&(name, brief.transaction, billet.lot))?;
            pieces.push((key, name.into(), brief.residue, length));
        }
        let weights: Vec<_> = pieces.iter().map(|(k, _, _, mm)| (*k, *mm)).collect();
        if weights.iter().map(|(_, mm)| mm).sum::<u64>() != u64::from(billet.length_mm) {
            return Err("cut geometry is inconsistent".into());
        }
        let mass = allocate(total, &weights)?;
        for (id, name, at, _) in pieces {
            let grams = mass[&id];
            if grams == 0 {
                return Err("refine stock units to preserve every cut".into());
            }
            let from = vec![Portion {
                lot: billet.lot,
                component,
                grams,
            }];
            let mut lot = Lot::single(id, &name, at, component, grams);
            lot.uncertainty_g = ledger.uncertainty_g(&from)?;
            products.push(Product { lot, from });
        }
    }
    let change = Change {
        transaction: brief.transaction,
        holder: brief.holder,
        geometry: ledger.geometry(),
        until_s: brief.at_s.checked_add(1).ok_or("clock overflow")?,
        inputs: products
            .iter()
            .flat_map(|p| p.from.iter().copied())
            .collect(),
        outputs: products,
        boundary: Boundary::Internal,
    };
    let mut trial = ledger.clone();
    trial.reserve(trial.revision(), brief.at_s, change.clone())?;
    Ok(Some(change))
}

fn bounds(terrain: &Terrain, part: &Part) -> Option<([usize; 2], [usize; 2])> {
    let [lo, hi] = part.bounds();
    let corners = [lo, hi].map(|v| [0, 1].map(|i| (v[i] - terrain.origin_m[i]) / terrain.cell_m));
    let a = [0, 1].map(|i| (corners[0][i].floor() as usize).min(terrain.size[i]));
    let b = [0, 1].map(|i| (corners[1][i].ceil() as usize).min(terrain.size[i]));
    (a[0] < b[0] && a[1] < b[1]).then_some((a, b))
}

struct Plot<'a> {
    terrain: &'a Terrain,
    brief: &'a Brief,
    occupied: BTreeSet<usize>,
    water: Water,
    hours: Option<Vec<f64>>,
    source: Digest,
    drawing: Digest,
    cuts: &'a [Cut],
    change: Option<&'a Change>,
    remove: BTreeMap<u64, u64>,
    world: &'a World,
}

impl Plot<'_> {
    fn route(
        &self,
        min: [usize; 2],
        end: [usize; 2],
        budget: &mut usize,
    ) -> Result<Vec<[usize; 2]>, String> {
        let Some(start) = self.brief.access_from else {
            return Ok(Vec::new());
        };
        let [w, h] = self.terrain.size;
        let open = |p: [usize; 2]| {
            p[0] < w
                && p[1] < h
                && !self.occupied.contains(&self.terrain.index(p))
                && !((min[0]..end[0]).contains(&p[0]) && (min[1]..end[1]).contains(&p[1]))
                && self.water.fill_depth_m[self.terrain.index(p)] <= self.brief.max_ponding_m
        };
        if !open(start) {
            return Err("access origin blocked".into());
        }
        let mut came = BTreeMap::from([(start, start)]);
        let mut todo = VecDeque::from([start]);
        while let Some(p) = todo.pop_front() {
            if came.len() > 65_536 || *budget == 0 {
                return Err("access search budget exhausted".into());
            }
            *budget -= 1;
            for [dx, dy] in [[0, 1], [1, 0], [-1, 0], [0, -1]] {
                let (Some(x), Some(y)) = (p[0].checked_add_signed(dx), p[1].checked_add_signed(dy))
                else {
                    continue;
                };
                if (min[0]..end[0]).contains(&x) && (min[1]..end[1]).contains(&y) {
                    let mut path = vec![p];
                    let mut at = p;
                    while at != start {
                        at = came[&at];
                        path.push(at);
                    }
                    path.reverse();
                    return Ok(path);
                }
                let q = [x, y];
                if open(q) && !came.contains_key(&q) {
                    came.insert(q, p);
                    todo.push_back(q);
                }
            }
        }
        Err("cannot reach footprint".into())
    }

    fn layout(
        &self,
        cell: [usize; 2],
        rotated: bool,
        budget: &mut usize,
    ) -> Result<Layout, String> {
        let mut size = self.brief.footprint;
        if rotated {
            size.swap(0, 1);
        }
        if (0..2).any(|i| {
            cell[i] > self.terrain.size[i].saturating_sub(size[i]) || size[i] > self.terrain.size[i]
        }) {
            return Err("outside survey".into());
        }
        let cost = size[0] * size[1] + self.brief.elements.len().pow(2);
        if *budget < cost {
            *budget = 0;
            return Err("layout budget exhausted".into());
        }
        *budget -= cost;
        let end = [cell[0] + size[0], cell[1] + size[1]];
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut ponding_m = 0f64;
        let mut hours = self.hours.as_ref().map(|_| 24f64);
        for y in cell[1]..end[1] {
            for x in cell[0]..end[0] {
                let i = self.terrain.index([x, y]);
                if self.occupied.contains(&i) {
                    return Err(format!("protected or occupied cell {i}"));
                }
                low = low.min(self.terrain.heights_m[i]);
                high = high.max(self.terrain.heights_m[i]);
                ponding_m = ponding_m.max(self.water.fill_depth_m[i]);
                if let (Some(h), Some(v)) = (&mut hours, &self.hours) {
                    *h = (*h).min(v[i]);
                }
            }
        }
        let rise_m = high - low;
        if rise_m > self.brief.max_rise_m {
            return Err(format!("terrain rise {rise_m:.3} m"));
        }
        if ponding_m > self.brief.max_ponding_m {
            return Err(format!("ponding {ponding_m:.3} m"));
        }
        if let (Some(h), Some(b)) = (hours, &self.brief.bed)
            && h < b.min_hours
        {
            return Err(format!("only {h:.2} hours of direct light"));
        }
        let access = self.route(cell, end, budget)?;
        let scale = self.terrain.cell_m;
        let origin = [0, 1].map(|i| self.terrain.origin_m[i] + cell[i] as f64 * scale);
        let mut edit = Geometry {
            remove: self.remove.clone(),
            put: vec![],
        };
        let mut residue_g = 0u64;
        let mut haul_g_m = 0.;
        if let Some(c) = self.change {
            let ledger = self.world.ledger.as_ref().ok_or("missing ledger")?;
            for p in &c.inputs {
                let lot = ledger.lot(p.lot).ok_or("missing billet")?;
                let [e, n] = ledger
                    .location(lot.at)
                    .ok_or("missing store")?
                    .east_north_mm;
                haul_g_m += p.grams as f64
                    * (e as f64 * 0.001 - origin[0]).hypot(n as f64 * 0.001 - origin[1]);
            }
            for product in &c.outputs {
                if !self.cuts.iter().any(|cut| cut.product == product.lot.id) {
                    residue_g = residue_g
                        .checked_add(product.lot.mass()?)
                        .ok_or("residue mass overflow")?;
                }
            }
        }
        for e in &self.brief.elements {
            let cut = self
                .cuts
                .iter()
                .find(|c| c.element == e.id)
                .ok_or("missing assignment")?;
            let mut dims = e.size_mm.map(|n| n as f64 * 0.001);
            let [x, y, z] = [0, 1, 2].map(|i| e.offset_mm[i] as f64 * 0.001 + dims[i] * 0.5);
            let at = if rotated {
                dims.swap(0, 1);
                [
                    origin[0] + size[0] as f64 * scale - y,
                    origin[1] + x,
                    high + z,
                ]
            } else {
                [origin[0] + x, origin[1] + y, high + z]
            };
            let mut part = Part::proxy(e.id, &e.name, at, dims);
            part.origin = Origin::Plan {
                brief: self.drawing,
                element: e.id,
            };
            part.stock = Some(StockRef {
                lot: cut.product,
                location: self.brief.destination,
            });
            if self.world.parts.contains_key(&e.id) || self.world.retired.contains(&e.id) {
                return Err("element identity already used".into());
            }
            let overlaps = edit.put.iter().any(|p| {
                (0..3)
                    .all(|i| (p.centre_m[i] - at[i]).abs() < (p.extent_m[i] + dims[i]) * 0.5 - 1e-8)
            });
            if overlaps {
                return Err(format!("{} intersects a prior element", e.name));
            }
            if z - dims[2] * 0.5 > 1e-6
                && !edit.put.iter().any(|p| {
                    e.after.contains(&p.id)
                        && (p.centre_m[2] + p.extent_m[2] * 0.5 - at[2] + dims[2] * 0.5).abs()
                            < 1e-6
                        && (0..2).all(|i| {
                            (p.centre_m[i] - at[i]).abs() < (p.extent_m[i] + dims[i]) * 0.5 - 1e-8
                        })
                })
            {
                return Err(format!(
                    "{} has no supporting contact at installation",
                    e.name
                ));
            }
            edit.put.push(part);
        }
        if self.brief.elements.is_empty() {
            let id = identity(&("bed", self.drawing))?;
            if self.world.parts.contains_key(&id) || self.world.retired.contains(&id) {
                return Err("garden identity already used".into());
            }
            let [a, b] = size.map(|v| v as f64 * scale);
            let mut part = Part::proxy(
                id,
                &self.brief.name,
                [origin[0] + a * 0.5, origin[1] + b * 0.5, high + 0.005],
                [a, b, 0.01],
            );
            part.origin = Origin::Plan {
                brief: self.drawing,
                element: id,
            };
            edit.put.push(part);
        }
        let choice = digest(&(self.source, self.drawing, cell, rotated, &edit, &self.cuts))?;
        let mut assumptions = vec![
                Water::ASSUMPTIONS.into(),
                "Cell-average terrain, rasterized roofs for direct sunlight, axis-aligned elements, uniform mass along each measured billet. Haul is a lower bound.".into(),
                "Contact and order checked. Structural response, settlement and connection capacities require specialist review.".into(),
            ];
        if !edit.remove.is_empty() {
            assumptions.push("Only the listed donors are dismantled. Sections use rectangular proxies rounded to millimetres. Grade and defects are supplied by the operator. Measured lengths reserve at least three standard deviations at each end.".into());
        }
        Ok(Layout {
            choice,
            cell,
            rotated,
            access,
            rise_m,
            ponding_m,
            hours,
            cuts: self.cuts.to_vec(),
            edit,
            change: self.change.cloned(),
            residue_g,
            haul_g_m,
            assumptions,
        })
    }
}

impl World {
    pub(super) fn plan(
        &mut self,
        brief: Brief,
        stop: &dyn Fn() -> bool,
    ) -> Result<Alternatives, String> {
        self.plan_stock(brief, BTreeMap::new(), stop)
    }

    pub(super) fn plan_from_parts(
        &mut self,
        request: PartBrief,
        stop: &dyn Fn() -> bool,
    ) -> Result<Alternatives, String> {
        let terrain = self.terrain.as_ref().ok_or("select terrain first")?;
        let ledger = self
            .ledger
            .as_ref()
            .ok_or("weigh the selected parts first")?;
        let mut brief = request.brief;
        if request.donors.is_empty()
            || brief.elements.is_empty()
            || brief.stock.len().saturating_add(request.donors.len()) > 512
        {
            return Err("select donors and an assembly within the stock budget".into());
        }
        let parents: BTreeSet<_> = self.parts.values().filter_map(|p| p.parent).collect();
        let mut donors = BTreeMap::new();
        let mut inspected = 0usize;
        for d in request.donors {
            if stop() {
                return Err("planning cancelled".into());
            }
            let part = self
                .parts
                .get(&d.part)
                .filter(|p| p.revision == d.revision && d.axis < 3)
                .ok_or("missing or changed donor, or invalid cutting axis")?;
            if parents.contains(&part.id) || part.parent.is_some() {
                return Err("detach a donor from its assembly before cutting".into());
            }
            let lot = part
                .stock
                .and_then(|r| ledger.lot(r.lot))
                .ok_or("weigh the donor first")?;
            let mut centres = vec![part.centre_m];
            let sigma = if let Origin::Observation { camera, subject } = &part.origin {
                let layer = self.observations.get(camera).ok_or("missing survey")?;
                let track = layer.tracks.get(subject).ok_or("missing donor")?;
                let weighing = self.measured.get(&lot.id).ok_or("missing donor weighing")?;
                let (pin, centre, extent, sigma) = weighing.latest();
                if !track.visible
                    || !track.promoted
                    || track.last_seen != pin.digest
                    || &layer.pin != pin
                    || track.extent_m != extent
                    || track.at_m != centre
                    || track.sigma_m != sigma
                    || part.extent_m != weighing.extent_m
                {
                    return Err("reconcile the recaptured donor before cutting".into());
                }
                // A private translation cannot release a protected source.
                for at in [weighing.centre_m, centre] {
                    if !centres.contains(&at) {
                        centres.push(at);
                    }
                }
                // The proxy retains its original dimensions. Account for
                // any smaller reconfirmed length in the cutting allowance.
                let loss = (part.extent_m[d.axis] - extent[d.axis]).max(0.);
                sigma.max(weighing.sigma_m) + loss / 6.
            } else {
                0.
            };
            let mut envelope = Part::proxy(
                part.id,
                &part.name,
                part.centre_m,
                part.extent_m.map(|v| v + 6. * sigma),
            );
            for at in centres {
                envelope.centre_m = at;
                let Some((low, high)) = bounds(terrain, &envelope) else {
                    continue;
                };
                inspected += (high[0] - low[0]) * (high[1] - low[1]);
                if inspected > 1_048_576 {
                    return Err("donor footprint budget exhausted".into());
                }
                for y in low[1]..high[1] {
                    for x in low[0]..high[0] {
                        let i = terrain.index([x, y]);
                        if terrain.protected.contains(&i) || terrain.drainage.contains(&i) {
                            return Err(format!("donor {} intersects a protected cell", part.id));
                        }
                    }
                }
            }
            let dims = part.extent_m.map(|n| (n * 1000.).round());
            if dims.iter().any(|v| !(1.0..=u32::MAX as f64).contains(v)) {
                return Err("use millimetre-scale rectangular stock".into());
            }
            let dims = dims.map(|v| v as u32);
            if donors.insert(lot.id, (part.id, part.revision)).is_some() {
                return Err("a donor can be offered only once".into());
            }
            brief.stock.push(Billet {
                lot: lot.id,
                revision: digest(lot)?,
                section_mm: [dims[(d.axis + 1) % 3], dims[(d.axis + 2) % 3]],
                length_mm: dims[d.axis],
                allowance_mm: d.allowance_mm.max((6000. * sigma).ceil() as u32),
                defects_mm: d.defects_mm,
                grade: d.grade,
            });
        }
        self.plan_stock(brief, donors, stop)
    }

    fn plan_stock(
        &mut self,
        mut brief: Brief,
        donors: BTreeMap<u64, (u64, u64)>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Alternatives, String> {
        let terrain = self.terrain.as_ref().ok_or("select terrain first")?;
        if brief.stock.iter().any(|b| self.standing(b.lot)) {
            return Err("Select processed stock. A retained tree still belongs to the site".into());
        }
        brief.validate(self, terrain, &donors)?;
        let selected = brief.select.take();
        let mut result = Alternatives {
            candidates: vec![],
            rejected: vec![],
            examined: 0,
            exhausted: false,
            installed: None,
        };
        let mut cuts = Vec::new();
        let change = stock(self, &brief, &mut result, &mut cuts, stop)?;
        if !brief.elements.is_empty() && change.is_none() {
            if selected.is_some() {
                return Err("stock no longer supports selected plan".into());
            }
            return Ok(result);
        }
        // Only dismantle accepted donors. An unused offer remains visible
        // to both collision and shading, including when loose stock wins.
        let remove: BTreeMap<_, _> = cuts
            .iter()
            .filter_map(|c| donors.get(&c.from).copied())
            .collect();
        let mut occupied = terrain.protected.clone();
        occupied.extend(&terrain.drainage);
        // Rasterize the roof envelope once. Receivers on a roof are already
        // excluded by occupancy. This bounds sunlight cost by samples times
        // grid size regardless of the number of overlapping observations.
        let mut roofs = brief.bed.as_ref().map(|_| terrain.heights_m.clone());
        let mut cells = 0usize;
        let mut occupy = |part: &Part| -> Result<(), String> {
            if stop() {
                return Err("planning cancelled".into());
            }
            if let Some((min, end)) = bounds(terrain, part) {
                cells += (end[0] - min[0]) * (end[1] - min[1]);
                if cells > 1_048_576 {
                    return Err("occupied area budget exhausted".into());
                }
                let top = part.bounds()[1][2];
                for y in min[1]..end[1] {
                    for x in min[0]..end[0] {
                        let i = terrain.index([x, y]);
                        occupied.insert(i);
                        if let Some(heights) = &mut roofs {
                            heights[i] = heights[i].max(top);
                        }
                    }
                }
            }
            Ok(())
        };
        for part in self.parts.values().filter(|p| !remove.contains_key(&p.id)) {
            occupy(part)?;
        }
        for track in self
            .observations
            .values()
            .flat_map(|v| v.tracks.values())
            .filter(|t| !t.promoted)
        {
            occupy(&Part::proxy(
                1,
                &track.name,
                track.at_m,
                track.extent_m.map(|v| v + 6. * track.sigma_m),
            ))?;
        }
        let hours = if let (Some(b), Some(heights)) = (&brief.bed, roofs) {
            let shade = HeightGrid::new(terrain.size[0], terrain.size[1], terrain.cell_m, heights)?;
            let sun = SunHours::compute(
                Arc::new(shade),
                b.latitude,
                b.longitude,
                b.day_jd,
                1,
                b.samples,
            )?;
            Some(sun.hours().collect())
        } else {
            None
        };
        let plot = Plot {
            brief: &brief,
            terrain,
            occupied,
            water: Water::derive(&terrain.grid()?),
            world: self,
            hours,
            source: digest(self)?,
            drawing: digest(&brief)?,
            cuts: &cuts,
            change: change.as_ref(),
            remove,
        };
        let sites = if brief.candidate_sites.is_empty() {
            terrain.heights_m.len()
        } else {
            brief.candidate_sites.len()
        };
        let mut visited = BTreeSet::new();
        let mut budget = 1usize << 23;
        'search: for i in 0..sites {
            let cell = brief
                .candidate_sites
                .get(i)
                .copied()
                .unwrap_or([i % terrain.size[0], i / terrain.size[0]]);
            if !visited.insert(cell) {
                continue;
            }
            for rotated in [false, true] {
                if rotated && !brief.rotate {
                    break;
                }
                if stop() {
                    return Err("planning cancelled".into());
                }
                if budget == 0
                    || result.examined >= brief.max_nodes
                    || result.candidates.len() >= brief.max_alternatives
                {
                    result.exhausted = true;
                    break 'search;
                }
                result.examined += 1;
                match plot.layout(cell, rotated, &mut budget) {
                    Ok(layout) => result.candidates.push(layout),
                    Err(why) => {
                        if why.contains("budget exhausted") {
                            result.exhausted = true;
                        }
                        if result.rejected.len() < 128 {
                            result
                                .rejected
                                .push(format!("{cell:?} rotation {rotated} · {why}"));
                        }
                    }
                }
            }
        }
        result.candidates.sort_by(|a, b| {
            a.haul_g_m
                .total_cmp(&b.haul_g_m)
                .then(a.rise_m.total_cmp(&b.rise_m))
                .then(a.ponding_m.total_cmp(&b.ponding_m))
                .then(a.choice.cmp(&b.choice))
        });
        if let Some(id) = selected {
            let plan = result
                .candidates
                .iter()
                .find(|c| c.choice == id)
                .ok_or("changed or unavailable plan")?;
            if let Some(c) = &plan.change {
                let expected = self.stock()?.revision();
                self.lease(expected, brief.at_s, c.clone())?;
                self.post(brief.at_s, c, plan.edit.clone())?;
            } else {
                self.edit(plan.edit.clone(), None)?;
            }
            result.installed = Some(id);
        }
        Ok(result)
    }
}
