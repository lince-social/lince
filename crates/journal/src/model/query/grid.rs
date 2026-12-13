//! The spatial index of a projection (design item D04.1) and interest as cell ranges (D04.7).
//!
//! **The index named.** A hashed grid keyed by integer cells: a point in metres of the
//! document's root frame falls in cell `floor(p / edge)` on each axis, and each cell holds the
//! occurrences whose points fall in it. Model occurrences are points here (a definition carries
//! no extent yet), so one level serves; a second level is for when definitions carry bounds.
//!
//! **Linear scan first.** Below [`LINEAR_BELOW`] entries, and whenever a region covers more
//! cells than the index holds entries, a query scans the entries instead of probing cells: at
//! the fixture's 64 objects the scan is the cheaper of the two, and it is kept while it wins.
//! Either way the work depends only on what the index holds, which for a projection is what its
//! principal may see.

use std::collections::{BTreeSet, HashMap};

use lince_scene::doc::Occurrence;

use super::Work;

/// Below this many entries a query scans them all.
pub const LINEAR_BELOW: usize = 64;
/// The most cell rows an [`Interest`] spans; a larger region is scanned linearly and cannot be
/// subscribed to.
pub const MAX_RANGES: usize = 4_096;
/// The edge of a cell, in metres, when none valid is given.
pub const DEFAULT_EDGE: f64 = 1.0;

/// An axis-aligned box in metres of the document's root frame, both corners included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    /// The box of one point.
    pub fn around(p: [f64; 3]) -> Bounds {
        Bounds { min: p, max: p }
    }

    /// Finite, with its least corner first on every axis.
    pub fn valid(&self) -> bool {
        (0..3).all(|i| {
            self.min[i].is_finite() && self.max[i].is_finite() && self.min[i] <= self.max[i]
        })
    }

    /// Whether `p` lies inside, faces included.
    pub fn contains(&self, p: [f64; 3]) -> bool {
        (0..3).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
    }

    /// The box grown to hold `p`.
    pub fn grow(&mut self, p: [f64; 3]) {
        for (i, v) in p.iter().enumerate() {
            self.min[i] = self.min[i].min(*v);
            self.max[i] = self.max[i].max(*v);
        }
    }
}

/// An integer cell of the grid: `[x, y, z]`.
pub type Cell = [i64; 3];

/// The cell that holds `p` in a grid of cells `edge` metres wide (a value out of range
/// saturates).
pub fn cell_of(p: [f64; 3], edge: f64) -> Cell {
    p.map(|v| (v / edge).floor() as i64)
}

/// One row of cells: `x[0]..=x[1]` at `y`, `z`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellRange {
    pub z: i64,
    pub y: i64,
    pub x: [i64; 2],
}

impl CellRange {
    /// The cells it spans.
    pub fn cells(&self) -> u64 {
        let width = i128::from(self.x[1]) - i128::from(self.x[0]) + 1;
        u64::try_from(width.max(0)).unwrap_or(u64::MAX)
    }
}

/// An interest: a set of cell-id ranges (D04.7), ordered by row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interest {
    ranges: Vec<CellRange>,
}

impl Interest {
    /// The cells `region` touches, one range per row; `None` for a region that is not valid or
    /// spans more than [`MAX_RANGES`] rows.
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

    /// Its ranges, ordered by row.
    pub fn ranges(&self) -> &[CellRange] {
        &self.ranges
    }

    /// The cells it spans.
    pub fn cells(&self) -> u64 {
        self.ranges
            .iter()
            .fold(0u64, |n, r| n.saturating_add(r.cells()))
    }

    /// Whether it holds `cell`.
    pub fn contains(&self, cell: Cell) -> bool {
        let row = (cell[2], cell[1]);
        let first = self.ranges.partition_point(|r| (r.z, r.y) < row);
        self.ranges[first..]
            .iter()
            .take_while(|r| (r.z, r.y) == row)
            .any(|r| r.x[0] <= cell[0] && cell[0] <= r.x[1])
    }
}

/// A hashed grid of occurrences by the cell their point falls in.
#[derive(Clone, Debug)]
pub struct Grid {
    edge: f64,
    cells: HashMap<Cell, BTreeSet<Occurrence>>,
    points: HashMap<Occurrence, [f64; 3]>,
}

impl Grid {
    /// An empty grid of cells `edge` metres wide ([`DEFAULT_EDGE`] for an edge that is not
    /// finite and positive).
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

    /// The edge of a cell, in metres.
    pub fn edge(&self) -> f64 {
        self.edge
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Puts `key` at `p`, replacing where it was.
    pub fn insert(&mut self, key: Occurrence, p: [f64; 3]) {
        self.remove(&key);
        self.cells
            .entry(cell_of(p, self.edge))
            .or_default()
            .insert(key.clone());
        self.points.insert(key, p);
    }

    /// Takes `key` out; whether it was there.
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

    /// Ordered by occurrence so dense cells can continue with a logarithmic
    /// seek. A continuation never walks the prefix a second time.
    pub(super) fn occupants(&self, cell: Cell) -> Option<&BTreeSet<Occurrence>> {
        self.cells.get(&cell)
    }

    /// Choose the same scan as `within` without materializing a potentially
    /// large row list just to find that the planning slice cannot afford it.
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

    /// The keys whose points lie in `region`, in no particular order; `work` counts the cells
    /// probed and the candidates tested.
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
