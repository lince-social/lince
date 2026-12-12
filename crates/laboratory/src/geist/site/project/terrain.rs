//! Selected terrain is a cell-averaged surface. Cells have equal areas
//! within one grid. Drainage is recomputed over the complete catchment.
use super::{Component, Digest, Geometry, World, digest, identity};
use crate::geist::site::{
    earth::{Densities, Volumes},
    stock::{Boundary, Change, Lot, Portion, Product},
};
use lince_world::site::{HeightGrid, Water};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terrain {
    pub size: [usize; 2],
    pub origin_m: [f64; 2],
    pub cell_m: f64,
    pub heights_m: Vec<f64>,
    pub protected: BTreeSet<usize>,
    pub drainage: BTreeSet<usize>,
    pub max_extra_drain_cells: usize,
    pub max_ponding_m: f64,
}

impl Terrain {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.size.contains(&0)
            || self.size[0].checked_mul(self.size[1]) != Some(self.heights_m.len())
            || self.heights_m.len() > 4_194_304
            || !self.origin_m.iter().all(|v| (-1e8..=1e8).contains(v))
            || !(0.001..=1e5).contains(&self.cell_m)
            || !(0.0..=1e5).contains(&self.max_ponding_m)
            || self.heights_m.iter().any(|v| !(-1e6..=1e6).contains(v))
            || self
                .protected
                .iter()
                .chain(&self.drainage)
                .any(|i| *i >= self.heights_m.len())
        {
            return Err("invalid terrain, protected region or drainage evidence".into());
        }
        Ok(())
    }

    pub(super) fn grid(&self) -> Result<HeightGrid, String> {
        self.validate()?;
        HeightGrid::new(
            self.size[0],
            self.size[1],
            self.cell_m,
            self.heights_m.clone(),
        )
        .map_err(String::from)
    }

    pub(super) fn cell(&self, at: [f64; 2]) -> Option<[usize; 2]> {
        let p = [0, 1].map(|i| ((at[i] - self.origin_m[i]) / self.cell_m).floor());
        (0..2)
            .all(|i| p[i] >= 0. && p[i] < self.size[i] as f64)
            .then(|| p.map(|v| v as usize))
    }

    pub(super) fn index(&self, [x, y]: [usize; 2]) -> usize {
        y * self.size[0] + x
    }

    /// Refinement copies each cell's average. Coarsening uses equal area
    /// weights. Protected boundaries must coincide with the coarser grid.
    pub fn resample(&self, refine: bool) -> Result<Self, String> {
        self.validate()?;
        if (refine && self.heights_m.len() > 1_048_576)
            || (!refine && self.size.iter().any(|n| n % 2 != 0))
        {
            return Err("unaligned or oversized terrain".into());
        }
        let size = self.size.map(|n| if refine { n * 2 } else { n / 2 });
        let mut result = Self {
            size,
            origin_m: self.origin_m,
            cell_m: self.cell_m * if refine { 0.5 } else { 2. },
            heights_m: Vec::with_capacity(size[0] * size[1]),
            protected: BTreeSet::new(),
            drainage: BTreeSet::new(),
            max_extra_drain_cells: if refine {
                self.max_extra_drain_cells
                    .checked_mul(4)
                    .ok_or("overflow")?
            } else {
                self.max_extra_drain_cells / 4
            },
            max_ponding_m: self.max_ponding_m,
        };
        for y in 0..size[1] {
            for x in 0..size[0] {
                let old = if refine {
                    [self.index([x / 2, y / 2]); 4]
                } else {
                    [
                        self.index([x * 2, y * 2]),
                        self.index([x * 2 + 1, y * 2]),
                        self.index([x * 2, y * 2 + 1]),
                        self.index([x * 2 + 1, y * 2 + 1]),
                    ]
                };
                let next = result.index([x, y]);
                let same = |set: &BTreeSet<usize>| -> Result<bool, String> {
                    let count = old.iter().filter(|i| set.contains(*i)).count();
                    match count {
                        0 => Ok(false),
                        4 => Ok(true),
                        _ => Err("preserve the finer protected boundary".into()),
                    }
                };
                if same(&self.protected)? {
                    result.protected.insert(next);
                }
                if same(&self.drainage)? {
                    result.drainage.insert(next);
                }
                result
                    .heights_m
                    .push(old.iter().map(|&i| self.heights_m[i]).sum::<f64>() * 0.25);
            }
        }
        result.validate()?;
        Ok(result)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grade {
    /// New elevations by row-major cell index, in the survey frame.
    pub to_m: BTreeMap<usize, f64>,
    pub expected_terrain: Digest,
    pub material: Component,
    pub density: Densities,
    pub bank: u64,
    /// A separately reserved source for fills exceeding the excavation.
    pub supplemental: Option<u64>,
    pub fill_location: u64,
    pub pile_location: u64,
    pub pile_capacity_m3: f64,
    pub holder: u64,
    pub expected_ledger: u64,
    pub transaction: u64,
    pub at_s: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grading {
    pub terrain: Digest,
    pub volumes: Volumes,
    pub bank_g: u64,
    pub fill_g: u64,
    pub supplemental_g: u64,
    pub pile_g: u64,
    pub rounding_g: [f64; 2],
    pub outputs: Vec<u64>,
    pub affected_cells: Vec<usize>,
    pub support_review: Vec<u64>,
    pub drainage_assumptions: String,
}

impl World {
    pub(super) fn grade(&mut self, change: Grade) -> Result<Grading, String> {
        let terrain = self.terrain.as_ref().ok_or("select terrain first")?;
        if digest(terrain)? != change.expected_terrain
            || change.to_m.is_empty()
            || change.to_m.len() > terrain.heights_m.len()
            || !(0.0..=1e8).contains(&change.pile_capacity_m3)
        {
            return Err("stale terrain or invalid patch size".into());
        }
        let d = change.density;
        if ![d.bank_kg_m3, d.compacted_kg_m3, d.loose_kg_m3]
            .iter()
            .all(|v| (1.0..=50_000.).contains(v))
        {
            return Err("invalid material density".into());
        }
        let mut next = terrain.clone();
        let mut volumes = Volumes::default();
        let area = terrain.cell_m.powi(2);
        for (&i, &to) in &change.to_m {
            if i >= terrain.heights_m.len()
                || terrain.protected.contains(&i)
                || terrain.drainage.contains(&i)
                || !(-1e6..=1e6).contains(&to)
            {
                return Err(format!("invalid or protected grade at cell {i}"));
            }
            let diff = terrain.heights_m[i] - to;
            volumes.cut_m3 += diff.max(0.) * area;
            volumes.fill_m3 += (-diff).max(0.) * area;
            next.heights_m[i] = to;
        }
        let bank = 1000. * volumes.cut_m3 * d.bank_kg_m3;
        let fill = 1000. * volumes.fill_m3 * d.compacted_kg_m3;
        if bank > 1e16
            || fill > 1e16
            || bank.max(fill) < 0.5
            || (bank > 0. && bank < 0.5)
            || (fill > 0. && fill < 0.5)
        {
            return Err("terrain motion beyond the material quantization range".into());
        }
        let bank_g = bank.round() as u64;
        let fill_g = fill.round() as u64;
        let supplemental_g = fill_g.saturating_sub(bank_g);
        let pile_g = bank_g.saturating_sub(fill_g);
        let pile_m3 = pile_g as f64 / (d.loose_kg_m3 * 1000.);
        if pile_m3 > change.pile_capacity_m3 {
            return Err("insufficient stockpile capacity".into());
        }
        let ledger = self
            .ledger
            .as_ref()
            .ok_or("terrain edit requires inventory")?;
        if pile_g > 0 {
            let at = ledger
                .location(change.pile_location)
                .ok_or("missing stockpile footprint")?;
            let cell = terrain
                .cell(at.east_north_mm.map(|v| v as f64 * 0.001))
                .ok_or("off-grid pile")?;
            let i = terrain.index(cell);
            if terrain.protected.contains(&i)
                || terrain.drainage.contains(&i)
                || change.to_m.contains_key(&i)
            {
                return Err("stockpile intersects the patch or protected region".into());
            }
            next.heights_m[i] += pile_m3 / area;
        }
        let before = Water::derive(&terrain.grid()?);
        let after = Water::derive(&next.grid()?);
        let mut affected_cells = Vec::new();
        let mut footprint = BTreeSet::new();
        for i in 0..terrain.heights_m.len() {
            let edited = next.heights_m[i] != terrain.heights_m[i];
            if edited {
                footprint.insert(i);
            }
            if edited
                || before.downstream[i] != after.downstream[i]
                || before.accumulation[i] != after.accumulation[i]
                || before.fill_depth_m[i] != after.fill_depth_m[i]
            {
                affected_cells.push(i);
                if terrain.drainage.contains(&i)
                    && after.accumulation[i].saturating_sub(before.accumulation[i])
                        > terrain.max_extra_drain_cells
                {
                    return Err(format!("drainage load exceeded at {i}"));
                }
                if after.fill_depth_m[i] > terrain.max_ponding_m
                    && after.fill_depth_m[i] > before.fill_depth_m[i]
                {
                    return Err(format!("ponding limit exceeded at {i}"));
                }
            }
        }
        let mut support_review = Vec::new();
        for part in self.parts.values() {
            let [lo, hi] = part.bounds();
            let a =
                [0, 1].map(|i| ((lo[i] - terrain.origin_m[i]) / terrain.cell_m).floor() as usize);
            let b =
                [0, 1].map(|i| ((hi[i] - terrain.origin_m[i]) / terrain.cell_m).floor() as usize);
            if a[0] >= terrain.size[0] || a[1] >= terrain.size[1] {
                continue;
            }
            let last =
                terrain.index([b[0].min(terrain.size[0] - 1), b[1].min(terrain.size[1] - 1)]);
            if footprint.range(terrain.index(a)..=last).any(|i| {
                let x = *i % terrain.size[0];
                x >= a[0] && x <= b[0]
            }) {
                support_review.push(part.id);
            }
        }
        let component = change.material;
        let mut outputs = Vec::new();
        for (suffix, name, g, at) in [
            ("fill", "Compacted fill", fill_g, change.fill_location),
            ("pile", "Loose stockpile", pile_g, change.pile_location),
        ] {
            if g == 0 {
                continue;
            }
            let id = identity(&("grade", change.transaction, suffix))?;
            let mut from = Vec::new();
            let local = g.min(bank_g);
            if local > 0 {
                from.push(Portion {
                    lot: change.bank,
                    component,
                    grams: local,
                });
            }
            if g > local {
                from.push(Portion {
                    lot: change.supplemental.ok_or("additional stock required")?,
                    component,
                    grams: g - local,
                });
            }
            let mut lot = Lot::single(id, name, at, component, g);
            lot.uncertainty_g = ledger.uncertainty_g(&from)?;
            outputs.push(Product { lot, from });
        }
        let posted = Change {
            transaction: change.transaction,
            holder: change.holder,
            geometry: ledger.geometry(),
            until_s: change.at_s.checked_add(1).ok_or("clock overflow")?,
            inputs: outputs
                .iter()
                .flat_map(|p| p.from.iter().copied())
                .collect(),
            outputs,
            boundary: Boundary::Internal,
        };
        let outputs = posted.outputs.iter().map(|p| p.lot.id).collect();
        self.lease(change.expected_ledger, change.at_s, posted.clone())?;
        self.post(change.at_s, &posted, Geometry::default())?;
        let terrain = digest(&next)?;
        self.terrain = Some(next);
        Ok(Grading {
            terrain,
            volumes,
            bank_g,
            fill_g,
            supplemental_g,
            pile_g,
            rounding_g: [bank - bank_g as f64, fill - fill_g as f64],
            outputs,
            affected_cells,
            support_review,
            drainage_assumptions: Water::ASSUMPTIONS.into(),
        })
    }
}
