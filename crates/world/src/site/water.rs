use super::HeightGrid;
use std::{cmp::Ordering, collections::BinaryHeap};

/// A geometric estimate under uniform rain and no infiltration.
pub struct Water {
    /// Downstream cell index. Boundary cells without a downhill neighbour drain off-plot.
    pub downstream: Vec<Option<usize>>,
    /// Contributing area in grid cells, including the cell itself.
    pub accumulation: Vec<usize>,
    /// Water depth at the lowest spill elevation, metres.
    pub fill_depth_m: Vec<f64>,
}

impl Water {
    pub const ASSUMPTIONS: &'static str = "Geometric estimate, uniform rain and no infiltration";

    /// Channel cells for a caller-selected minimum contributing area.
    pub fn channels(&self, minimum_cells: usize) -> impl Iterator<Item = usize> + '_ {
        self.accumulation
            .iter()
            .enumerate()
            .filter_map(move |(i, n)| (*n >= minimum_cells).then_some(i))
    }

    pub fn derive(grid: &HeightGrid) -> Self {
        let n = grid.ground.len();
        let mut filled = grid.ground.clone();
        let mut downstream = vec![None; n];
        let mut reached = vec![false; n];
        let mut heap = BinaryHeap::new();
        for (i, visited) in reached.iter_mut().enumerate() {
            let (x, y) = (i % grid.width, i / grid.width);
            if x == 0 || y == 0 || x + 1 == grid.width || y + 1 == grid.height {
                *visited = true;
                heap.push(Front(filled[i], i));
            }
        }
        // Priority flood from every open edge. A discovery parent gives flats
        // a deterministic path back to the spill, including closed depressions.
        let mut order = Vec::with_capacity(n);
        while let Some(Front(level, i)) = heap.pop() {
            order.push(i);
            for (j, _) in neighbours(grid, i) {
                if !reached[j] {
                    reached[j] = true;
                    downstream[j] = Some(i);
                    filled[j] = level.max(filled[j]);
                    heap.push(Front(filled[j], j));
                }
            }
        }
        // A strictly lower neighbour is always earlier in flood order. Prefer
        // the steepest D8 descent; otherwise retain the flat's discovery parent.
        let mut accumulation = vec![1; n];
        for i in order.into_iter().rev() {
            let mut steepest = 0.0;
            for (j, length) in neighbours(grid, i) {
                let slope = (filled[i] - filled[j]) / length;
                if slope > steepest {
                    downstream[i] = Some(j);
                    steepest = slope;
                }
            }
            if let Some(j) = downstream[i] {
                let area = accumulation[i];
                accumulation[j] += area;
            }
        }
        Self {
            downstream,
            accumulation,
            fill_depth_m: filled
                .iter()
                .zip(&grid.ground)
                .map(|(f, g)| f - g)
                .collect(),
        }
    }
}

fn neighbours(grid: &HeightGrid, i: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
    (-1isize..=1).flat_map(move |dy| {
        (-1isize..=1).filter_map(move |dx| {
            let x = (i % grid.width).checked_add_signed(dx)?;
            let y = (i / grid.width).checked_add_signed(dy)?;
            if (dx == 0 && dy == 0) || x >= grid.width || y >= grid.height {
                return None;
            }
            let length = if dx != 0 && dy != 0 {
                std::f64::consts::SQRT_2
            } else {
                1.0
            };
            Some((y * grid.width + x, length))
        })
    })
}

#[derive(PartialEq)]
struct Front(f64, usize);
impl Eq for Front {}
impl PartialOrd for Front {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Front {
    fn cmp(&self, other: &Self) -> Ordering {
        // All elevations are finite, including signed zero.
        other
            .0
            .partial_cmp(&self.0)
            .unwrap()
            .then(other.1.cmp(&self.1))
    }
}
