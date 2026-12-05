//! Correspondence for two independently decoded source revisions. Indices never imply identity.
use crate::model::ModelMesh;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct Element {
    pub id: Option<String>,
    pub position: [f64; 3],
    pub normal: [f64; 3],
    /// Area, RMS vertex distance from the centroid and longest radial distance.
    pub shape: [f64; 3],
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn norm(v: [f64; 3]) -> f64 {
    v.iter().fold(0.0, |a: f64, &b| a.hypot(b))
}
impl Element {
    pub fn from_mesh(id: Option<String>, mesh: &ModelMesh) -> Option<Self> {
        let vertices = &mesh.data.vertices;
        if vertices.is_empty() {
            return None;
        }
        let mut position = [0.; 3];
        for v in vertices {
            for (c, p) in position.iter_mut().zip(v.pos) {
                *c += f64::from(p) / vertices.len() as f64
            }
        }
        let mut sum_sq = 0.;
        let mut max_r: f64 = 0.;
        for v in vertices {
            let r = norm(sub(v.pos.map(f64::from), position));
            sum_sq += r * r;
            max_r = max_r.max(r)
        }
        let (start, len) = mesh.data.levels.first()?.indices;
        let mut normal = [0.; 3];
        let mut area = 0.;
        for tri in mesh
            .data
            .indices
            .get(start as usize..start.checked_add(len)? as usize)?
            .chunks_exact(3)
        {
            let point = |i: u32| vertices.get(i as usize).map(|v| v.pos.map(f64::from));
            let a = point(tri[0])?;
            let u = sub(point(tri[1])?, a);
            let v = sub(point(tri[2])?, a);
            let cross = std::array::from_fn(|i| {
                u[(i + 1) % 3] * v[(i + 2) % 3] - u[(i + 2) % 3] * v[(i + 1) % 3]
            });
            for i in 0..3 {
                normal[i] += cross[i]
            }
            area += 0.5 * norm(cross);
        }
        Some(Self {
            id,
            position,
            normal,
            shape: [area, (sum_sq / vertices.len() as f64).sqrt(), max_r],
        })
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Match {
    Verified(usize),
    Review(Vec<usize>),
    Missing,
}

/// Shortest augmenting paths in a square cost matrix. Dummy rows/columns represent additions/deletions.
fn assignment(cost: &[Vec<f64>]) -> Vec<usize> {
    let n = cost.len();
    let mut u = vec![0.; n + 1];
    let mut v = u.clone();
    let mut owner = vec![0; n + 1];
    let mut prev = owner.clone();
    for i in 1..=n {
        owner[0] = i;
        let mut j = 0;
        let mut min = vec![f64::INFINITY; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[j] = true;
            let row = owner[j];
            let mut best = (f64::INFINITY, 0);
            for k in 1..=n {
                if !used[k] {
                    let d = cost[row - 1][k - 1] - u[row] - v[k];
                    if d < min[k] {
                        min[k] = d;
                        prev[k] = j
                    }
                    if min[k] < best.0 {
                        best = (min[k], k)
                    }
                }
            }
            for k in 0..=n {
                if used[k] {
                    u[owner[k]] += best.0;
                    v[k] -= best.0
                } else {
                    min[k] -= best.0
                }
            }
            j = best.1;
            if owner[j] == 0 {
                break;
            }
        }
        while j != 0 {
            let from = prev[j];
            owner[j] = owner[from];
            j = from
        }
    }
    let mut out = vec![0; n];
    for j in 1..=n {
        out[owner[j] - 1] = j - 1
    }
    out
}
/// Stable ids precede shape assignment. Ambiguous shape, position or normal changes require review.
pub fn compare(
    old: &[Element],
    new: &[Element],
    distance_m: f64,
    angle_deg: f64,
) -> Result<Vec<Match>, String> {
    if old.len().max(new.len()) > 256
        || !distance_m.is_finite()
        || distance_m < 0.
        || !(0.0..=180.0).contains(&angle_deg)
    {
        return Err("Invalid review size or correspondence tolerance".into());
    }
    for set in [old, new] {
        let mut names = BTreeSet::new();
        for e in set {
            if e.id
                .as_ref()
                .is_some_and(|s| s.is_empty() || !names.insert(s))
                || e.position
                    .iter()
                    .chain(&e.normal)
                    .chain(&e.shape)
                    .any(|x| !x.is_finite() || x.abs() > 1e100)
                || e.shape.iter().any(|x| *x < 0.)
            {
                return Err("Duplicate source identity or invalid element geometry".into());
            }
        }
    }
    let check = |a: &Element, b: &Element| {
        let lengths = norm(a.normal) * norm(b.normal);
        lengths > 0.
            && norm(sub(a.position, b.position)) <= distance_m
            && (a
                .normal
                .iter()
                .zip(b.normal)
                .map(|(x, y)| x * y)
                .sum::<f64>()
                / lengths)
                .clamp(-1., 1.)
                .acos()
                .to_degrees()
                <= angle_deg + 1e-9
    };
    let mut matches = vec![Match::Missing; old.len()];
    let mut taken = BTreeSet::new();
    let mut rows = Vec::new();
    for (i, a) in old.iter().enumerate() {
        if let Some(j) = new.iter().position(|b| a.id.is_some() && a.id == b.id) {
            taken.insert(j);
            matches[i] = if check(a, &new[j]) {
                Match::Verified(j)
            } else {
                Match::Review(vec![j])
            };
        } else {
            rows.push(i)
        }
    }
    let cols = (0..new.len())
        .filter(|j| !taken.contains(j))
        .collect::<Vec<_>>();
    let n = rows.len().max(cols.len());
    let mut costs = vec![vec![1.; n]; n];
    for (i, &a) in rows.iter().enumerate() {
        for (j, &b) in cols.iter().enumerate() {
            costs[i][j] = old[a]
                .shape
                .iter()
                .zip(new[b].shape)
                .map(|(x, y)| (x - y).abs() / x.max(y).max(1e-12))
                .sum::<f64>()
                / 3.;
        }
    }
    let choices = assignment(&costs);
    for (r, &i) in rows.iter().enumerate() {
        let mut candidates = (0..cols.len())
            .filter(|&c| costs[r][c] <= 0.15)
            .collect::<Vec<_>>();
        candidates.sort_by(|&a, &b| costs[r][a].total_cmp(&costs[r][b]));
        if let Some(&c) = candidates.first() {
            let unique = candidates
                .get(1)
                .is_none_or(|&second| costs[r][c] + 1e-10 < 0.7 * costs[r][second]);
            matches[i] = if c == choices[r] && unique && check(&old[i], &new[cols[c]]) {
                Match::Verified(cols[c])
            } else {
                Match::Review(candidates.into_iter().map(|j| cols[j]).collect())
            };
        }
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(id: &str, x: f64, s: f64) -> Element {
        Element {
            id: Some(id.into()),
            position: [x, 0., 0.],
            normal: [0., 0., 1.],
            shape: [s; 3],
        }
    }
    #[test]
    fn rename_delete_and_split() {
        let old = [e("door", 0., 2.), e("frame", 1., 8.)];
        let renamed = e("arch", 0., 2.);
        assert_eq!(
            compare(&old, std::slice::from_ref(&renamed), 0.01, 1.).unwrap(),
            vec![Match::Verified(0), Match::Missing]
        );
        assert!(
            matches!(&compare(&old,&[renamed,e("split",0.,2.)],0.01,1.).unwrap()[0],Match::Review(v) if v.len()==2)
        );
    }
}
