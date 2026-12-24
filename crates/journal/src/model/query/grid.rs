use std::collections::{BTreeSet, HashMap};

use lince_scene::doc::Occurrence;

use super::Work;

pub const LINEAR_BELOW: usize = 64;
pub const MAX_RANGES: usize = 4_096;
pub const DEFAULT_EDGE: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    pub fn around(p: [f64; 3]) -> Bounds {
        Bounds { min: p, max: p }
    }

    pub fn valid(&self) -> bool {
        (0..3).all(|i| {
            self.min[i].is_finite() && self.max[i].is_finite() && self.min[i] <= self.max[i]
        })
    }

    pub fn contains(&self, p: [f64; 3]) -> bool {
        (0..3).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
    }

    pub fn grow(&mut self, p: [f64; 3]) {
        for (i, v) in p.iter().enumerate() {
            self.min[i] = self.min[i].min(*v);
            self.max[i] = self.max[i].max(*v);
        }
    }
}

pub type Cell = [i64; 3];

pub fn cell_of(p: [f64; 3], edge: f64) -> Cell {
    p.map(|v| (v / edge).floor() as i64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellRange {
    pub z: i64,
    pub y: i64,
    pub x: [i64; 2],
}

impl CellRange {
    pub fn cells(&self) -> u64 {
        let width = i128::from(self.x[1]) - i128::from(self.x[0]) + 1;
        u64::try_from(width.max(0)).unwrap_or(u64::MAX)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interest {
    ranges: Vec<CellRange>,
}

impl Interest {
    pub fn of(region: &Bounds, edge: f64) -> Option<Interest> {
        if !region.valid() || !(edge.is_finite() && edge > 0.0) {
            return None;
        }
        let lo = cell_of(region.min, edge);
        let hi = cell_of(region.max, edge);
        let ys = hi[1].checked_sub(lo[1])?.checked_add(1)?;
        let zs = hi[2].checked_sub(lo[2])?.checked_add(1)?;
        let rows = usize::try_from(ys.checked_mul(zs)?).ok()?;
        if rows > MAX_RANGES {
            return None;
        }
        let mut ranges = Vec::with_capacity(rows);
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                ranges.push(CellRange {
                    z,
                    y,
                    x: [lo[0], hi[0]],
                });
            }
        }
        Some(Interest { ranges })
    }

    pub fn ranges(&self) -> &[CellRange] {
        &self.ranges
    }

    pub fn cells(&self) -> u64 {
        self.ranges
            .iter()
            .fold(0u64, |n, r| n.saturating_add(r.cells()))
    }

    pub fn contains(&self, cell: Cell) -> bool {
        let row = (cell[2], cell[1]);
        let first = self.ranges.partition_point(|r| (r.z, r.y) < row);
        self.ranges[first..]
            .iter()
            .take_while(|r| (r.z, r.y) == row)
            .any(|r| r.x[0] <= cell[0] && cell[0] <= r.x[1])
    }
}

#[derive(Clone, Debug)]
pub struct Grid {
    edge: f64,
    cells: HashMap<Cell, BTreeSet<Occurrence>>,
    points: HashMap<Occurrence, [f64; 3]>,
}

impl Grid {
    pub fn new(edge: f64) -> Grid {
        Grid {
            edge: if edge.is_finite() && edge > 0.0 {
                edge
            } else {
                DEFAULT_EDGE
            },
            cells: HashMap::new(),
            points: HashMap::new(),
        }
    }

    pub fn edge(&self) -> f64 {
        self.edge
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn insert(&mut self, key: Occurrence, p: [f64; 3]) {
        self.remove(&key);
        self.cells
            .entry(cell_of(p, self.edge))
            .or_default()
            .insert(key.clone());
        self.points.insert(key, p);
    }

    pub fn remove(&mut self, key: &Occurrence) -> bool {
        let Some(p) = self.points.remove(key) else {
            return false;
        };
        let cell = cell_of(p, self.edge);
        let emptied = match self.cells.get_mut(&cell) {
            Some(list) => {
                list.remove(key);
                list.is_empty()
            }
            None => false,
        };
        if emptied {
            self.cells.remove(&cell);
        }
        true
    }

    pub(super) fn occupants(&self, cell: Cell) -> Option<&BTreeSet<Occurrence>> {
        self.cells.get(&cell)
    }

    fn probe_size(&self, region: &Bounds) -> Option<u64> {
        if self.points.len() < LINEAR_BELOW || !region.valid() {
            return None;
        }
        let lo = cell_of(region.min, self.edge);
        let hi = cell_of(region.max, self.edge);
        let width =
            |axis: usize| u64::try_from(i128::from(hi[axis]) - i128::from(lo[axis]) + 1).ok();
        let rows = width(1)?.checked_mul(width(2)?)?;
        let cells = rows.checked_mul(width(0)?)?;
        (rows <= MAX_RANGES as u64 && cells <= self.points.len() as u64).then_some(cells)
    }

    fn probe(&self, region: &Bounds) -> Option<Interest> {
        self.probe_size(region)?;
        Interest::of(region, self.edge)
    }

    pub(super) fn bounded_work(&self, region: &Bounds) -> Option<Work> {
        let Some(cells) = self.probe_size(region) else {
            return (self.points.len() <= 4096).then_some(Work {
                linear: true,
                cells: 0,
                candidates: self.points.len() as u64,
            });
        };
        if cells > 256 {
            return None;
        }
        let interest = Interest::of(region, self.edge)?;
        let mut candidates = 0u64;
        for row in interest.ranges() {
            for x in row.x[0]..=row.x[1] {
                if let Some(list) = self.occupants([x, row.y, row.z]) {
                    candidates = candidates.saturating_add(list.len() as u64);
                    if candidates > 4096 {
                        return None;
                    }
                }
            }
        }
        Some(Work {
            linear: false,
            cells,
            candidates,
        })
    }

    pub fn within(&self, region: &Bounds, work: &mut Work) -> Vec<Occurrence> {
        let mut out = Vec::new();
        match self.probe(region) {
            None => {
                work.linear = true;
                for (key, p) in &self.points {
                    work.candidates = work.candidates.saturating_add(1);
                    if region.contains(*p) {
                        out.push(key.clone());
                    }
                }
            }
            Some(interest) => {
                for row in interest.ranges() {
                    for x in row.x[0]..=row.x[1] {
                        work.cells = work.cells.saturating_add(1);
                        let Some(list) = self.cells.get(&[x, row.y, row.z]) else {
                            continue;
                        };
                        for key in list {
                            work.candidates = work.candidates.saturating_add(1);
                            if self.points.get(key).is_some_and(|p| region.contains(*p)) {
                                out.push(key.clone());
                            }
                        }
                    }
                }
            }
        }
        out
    }
}
