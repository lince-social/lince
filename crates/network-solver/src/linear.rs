//! Partial-pivot LU. A fixed symmetric column/row permutation is compiled once
//! per topology. Numeric row pivoting may introduce additional fill.
use crate::Error;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(crate) struct Plan {
    order: Vec<usize>, // original index -> elimination index
    pattern: Vec<Vec<usize>>,
}

impl Plan {
    pub(crate) fn new(mut graph: Vec<BTreeSet<usize>>) -> Self {
        let n = graph.len();
        let mut order = vec![usize::MAX; n];
        let mut pattern = vec![vec![]; n];
        if n <= 64 {
            for (i, v) in order.iter_mut().enumerate() {
                *v = i;
            }
        } else {
            // Minimum-degree symbolic elimination on the MNA stamp graph.
            for k in 0..n {
                let i = (0..n)
                    .filter(|&i| order[i] == usize::MAX)
                    .min_by_key(|&i| (graph[i].len(), i))
                    .unwrap();
                order[i] = k;
                let neighbors = std::mem::take(&mut graph[i]);
                for &j in &neighbors {
                    graph[j].remove(&i);
                    graph[j].extend(neighbors.iter().copied().filter(|&l| l != j));
                    pattern[i].push(j);
                    pattern[j].push(i);
                }
            }
        }
        Self { order, pattern }
    }
    pub(crate) fn bytes(&self) -> usize {
        self.order.len() * size_of::<usize>()
            + self
                .pattern
                .iter()
                .map(|row| size_of::<Vec<usize>>() + row.capacity() * size_of::<usize>())
                .sum::<usize>()
    }
    pub(crate) fn system(&self) -> System<'_> {
        let n = self.order.len();
        let values = if n <= 64 {
            Matrix::Dense(vec![0.; n * n])
        } else {
            let mut rows = vec![BTreeMap::new(); n];
            for (i, row) in self.pattern.iter().enumerate() {
                for &j in row {
                    rows[self.order[i]].insert(self.order[j], 0.);
                }
            }
            Matrix::Sparse(rows)
        };
        System {
            order: &self.order,
            values,
            rhs: vec![0.; n],
        }
    }
}

enum Matrix {
    Dense(Vec<f64>),
    Sparse(Vec<BTreeMap<usize, f64>>),
}
pub(crate) struct System<'a> {
    order: &'a [usize],
    values: Matrix,
    rhs: Vec<f64>,
}
impl System<'_> {
    pub(crate) fn add(&mut self, i: Option<usize>, j: Option<usize>, v: f64) {
        if let (Some(i), Some(j)) = (i, j) {
            let (r, c) = (self.order[i], self.order[j]);
            match &mut self.values {
                Matrix::Dense(a) => a[r * self.rhs.len() + c] += v,
                Matrix::Sparse(a) => *a[r].entry(c).or_default() += v,
            }
        }
    }
    pub(crate) fn rhs(&mut self, i: Option<usize>, v: f64) {
        if let Some(i) = i {
            self.rhs[self.order[i]] += v;
        }
    }
    pub(crate) fn solve(mut self) -> Result<Vec<f64>, Error> {
        let b = &mut self.rhs;
        let n = b.len();
        for k in 0..n {
            let at = |r: usize| match &self.values {
                Matrix::Dense(a) => a[r * n + k],
                Matrix::Sparse(a) => a[r].get(&k).copied().unwrap_or(0.),
            };
            let p = (k..n)
                .max_by(|&r, &s| at(r).abs().total_cmp(&at(s).abs()))
                .unwrap();
            let pivot = at(p);
            if !pivot.is_finite() || pivot == 0. {
                return Err(Error::Singular);
            }
            b.swap(k, p);
            let pivot_rhs = b[k];
            match &mut self.values {
                Matrix::Dense(a) => {
                    for j in k..n {
                        a.swap(k * n + j, p * n + j);
                    }
                    for i in k + 1..n {
                        let f = a[i * n + k] / pivot;
                        for j in k + 1..n {
                            let upper = a[k * n + j];
                            a[i * n + j] -= f * upper;
                        }
                        b[i] -= f * pivot_rhs;
                    }
                }
                Matrix::Sparse(a) => {
                    a.swap(k, p);
                    let (prefix, tail) = a.split_at_mut(k + 1);
                    for (offset, row) in tail.iter_mut().enumerate() {
                        let f = row.remove(&k).unwrap_or(0.) / pivot;
                        if f != 0. {
                            for (&j, &v) in prefix[k].range(k + 1..) {
                                if v != 0. {
                                    *row.entry(j).or_default() -= f * v;
                                }
                            }
                            b[k + 1 + offset] -= f * pivot_rhs;
                        }
                    }
                }
            }
        }
        for i in (0..n).rev() {
            let (diag, sum) = match &self.values {
                Matrix::Dense(a) => (
                    a[i * n + i],
                    (i + 1..n).map(|j| a[i * n + j] * b[j]).sum::<f64>(),
                ),
                Matrix::Sparse(a) => (
                    a[i][&i],
                    a[i].range(i + 1..).map(|(&j, &v)| v * b[j]).sum::<f64>(),
                ),
            };
            b[i] = (b[i] - sum) / diag;
            if !b[i].is_finite() {
                return Err(Error::NonConverged);
            }
        }
        Ok(self.order.iter().map(|&i| b[i]).collect())
    }
}
