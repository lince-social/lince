//! The graph layout of a relation view (`04c` C13, `05g` §6, R24–R27, R49).
//!
//! Forces act in the Area's plane on positions relative to its target, every step while the
//! layout is warm:
//!
//! ```text
//! centre pull   −p × centre_pull
//! repulsion     pairs within 3 s, s = max(summed half-sizes) + clearance:
//!               repulsion × (1 − r/3)² ÷ max(r, ¼)², r = distance ÷ s, along the centre line
//! clearance     boxes grown by the clearance overlap: push along the axis of smaller overlap,
//!               ∝ overlap, scaled by √heat instead of heat
//! link spring   8 × (distance − rest), rest = both edge distances along the line
//!               + max(link spacing, clearance)
//! all × heat;   heat falls as e^(−cooling·t) and is cut to zero below 0.01;
//!               a member's total is limited to 100,000
//! ```
//!
//! Neighbours are found through a uniform grid whose cell is the largest reach of any pair, so
//! only the 3 × 3 cells around a member hold its neighbours. Iteration order is fixed (cells in
//! key order, members by index), so the sums are the same on every run (Y2).

use lince_wire::{AreaId, GraphLayout, Row};
use crate::geom::{V2, box_edge_distance};

/// Stiffness of a link spring, per second squared (R49).
pub const LINK_STIFFNESS: f64 = 8.0;
/// Stiffness of the clearance push, per second squared (DECISIONS.md D-10).
pub const CLEARANCE_STIFFNESS: f64 = 250.0;
/// Limit of one member's acceleration (R49).
pub const MAX_ACC: f64 = 100_000.0;
/// Below this the heat is zero and the layout computes nothing (R49).
pub const HEAT_FLOOR: f64 = 0.01;
/// Repulsion reaches this many times the pair's summed size (R49).
pub const REPULSION_REACH: f64 = 3.0;

/// One graph layout.
#[derive(Clone, Debug)]
pub struct Graph {
    pub area: AreaId,
    pub settings: GraphLayout,
    /// 1 after a disturbance, falling to 0.
    pub heat: f64,
    /// Sorted.
    pub members: Vec<Row>,
    /// Pairs of member indices, `i < j`, sorted, each link once.
    pub links: Vec<(u32, u32)>,
    /// Membership must be recomputed.
    pub dirty: bool,
}

impl Graph {
    pub fn new(area: AreaId, settings: GraphLayout) -> Graph {
        Graph { area, settings: sanitize(settings), heat: 1.0, members: Vec::new(), links: Vec::new(), dirty: true }
    }

    /// Back to full heat (R49's list of causes).
    pub fn restart(&mut self) {
        self.heat = 1.0;
    }

    pub fn is_warm(&self) -> bool {
        self.heat > 0.0
    }

    /// One step of cooling.
    pub fn cool(&mut self, dt: f64) {
        if self.heat > 0.0 {
            self.heat *= (-self.settings.cooling * dt).exp();
            if self.heat < HEAT_FLOOR {
                self.heat = 0.0;
            }
        }
    }

    /// Replaces the member set. Returns whether it changed.
    pub fn set_members(&mut self, members: Vec<Row>) -> bool {
        self.dirty = false;
        if members == self.members {
            return false;
        }
        self.members = members;
        true
    }

    /// The links whose two ends are members, as member indices, each once (R49: undirected).
    pub fn rebuild_links(&mut self, world_links: &[(Row, Row)]) -> bool {
        let mut links: Vec<(u32, u32)> = Vec::with_capacity(world_links.len());
        for &(a, b) in world_links {
            if let (Ok(i), Ok(j)) = (self.members.binary_search(&a), self.members.binary_search(&b))
                && i != j
            {
                links.push(((i.min(j)) as u32, (i.max(j)) as u32));
            }
        }
        links.sort_unstable();
        links.dedup();
        if links == self.links {
            return false;
        }
        self.links = links;
        true
    }
}

/// Clamps the five settings to their ranges (R49).
pub fn sanitize(s: GraphLayout) -> GraphLayout {
    let c = |v: f64, lo: f64, hi: f64, d: f64| if v.is_finite() { v.clamp(lo, hi) } else { d };
    let d = GraphLayout::default();
    GraphLayout {
        centre_pull: c(s.centre_pull, 0.0, 100.0, d.centre_pull),
        repulsion: c(s.repulsion, 0.0, 100_000.0, d.repulsion),
        link_spacing: c(s.link_spacing, 0.0, 10_000.0, d.link_spacing),
        clearance: c(s.clearance, 0.0, 10_000.0, d.clearance),
        cooling: c(s.cooling, 0.1, 10.0, d.cooling),
    }
}

/// Reused memory of the force pass.
#[derive(Clone, Debug, Default)]
pub struct LayoutScratch {
    keyed: Vec<(i64, u32)>,
    rep: Vec<V2>,
    clr: Vec<V2>,
    /// Pairs within repulsion reach in the last pass.
    pub pairs: u64,
    /// Pairs whose boxes were tested in the last pass.
    pub candidates: u64,
}

/// Packs a cell so that keys sort by (x cell, y cell): the y index's sign bit is flipped, which
/// maps signed order onto unsigned order in the low half.
#[inline]
fn key(cx: i64, cy: i64) -> i64 {
    (cx << 32) | ((cy as i32 as u32) ^ 0x8000_0000) as i64
}

#[inline]
fn unkey(k: i64) -> (i64, i64) {
    (k >> 32, (((k & 0xffff_ffff) as u32) ^ 0x8000_0000) as i32 as i64)
}

/// A fixed direction for two cards at the same centre, from their indices.
#[inline]
fn fallback_dir(i: u32, j: u32) -> V2 {
    let a = ((i as u64).wrapping_mul(2_654_435_761) ^ (j as u64).wrapping_mul(40_503)) % 3_600;
    let t = a as f64 * (std::f64::consts::TAU / 3_600.0);
    [t.cos(), t.sin()]
}

/// Accelerations of the members of a graph layout (units per second squared), before the mask
/// of which members receive forces. `pos` are relative to the Area's target; `half` are the
/// half-sizes of the cards' boxes.
pub fn layout_acc(s: &GraphLayout, heat: f64, pos: &[V2], half: &[V2], links: &[(u32, u32)], acc: &mut Vec<V2>, scr: &mut LayoutScratch) {
    let n = pos.len();
    acc.clear();
    acc.resize(n, [0.0, 0.0]);
    scr.pairs = 0;
    scr.candidates = 0;
    if n == 0 || heat <= 0.0 {
        return;
    }
    scr.rep.clear();
    scr.rep.resize(n, [0.0, 0.0]);
    scr.clr.clear();
    scr.clr.resize(n, [0.0, 0.0]);
    let clearance = s.clearance;

    // Centre pull.
    for i in 0..n {
        scr.rep[i] = [-pos[i][0] * s.centre_pull, -pos[i][1] * s.centre_pull];
    }

    // Repulsion and clearance between neighbours.
    if s.repulsion > 0.0 || clearance > 0.0 {
        let max_half = half.iter().fold(0.0f64, |m, h| m.max(h[0]).max(h[1]));
        let cell = (REPULSION_REACH * (2.0 * max_half + clearance)).max(1.0);
        let inv = 1.0 / cell;
        scr.keyed.clear();
        for (i, p) in pos.iter().enumerate() {
            scr.keyed.push((key((p[0] * inv).floor() as i64, (p[1] * inv).floor() as i64), i as u32));
        }
        scr.keyed.sort_unstable();
        let keyed = &scr.keyed;
        let (mut pairs, mut candidates) = (0u64, 0u64);
        let mut run = 0;
        while run < n {
            let k0 = keyed[run].0;
            let mut run_end = run + 1;
            while run_end < n && keyed[run_end].0 == k0 {
                run_end += 1;
            }
            let (cx, cy) = unkey(k0);
            // The three columns of neighbour cells: each is one contiguous range of keys.
            let mut ranges = [(0usize, 0usize); 3];
            for (r, dx) in (-1..=1).enumerate() {
                let lo = keyed.partition_point(|e| e.0 < key(cx + dx, cy - 1));
                let hi = keyed.partition_point(|e| e.0 <= key(cx + dx, cy + 1));
                ranges[r] = (lo, hi);
            }
            for a in run..run_end {
                let i = keyed[a].1 as usize;
                let (pi, hi) = (pos[i], half[i]);
                for &(lo, hi_r) in &ranges {
                    // Each pair once: only partners after this member in key order.
                    for &(_, j) in &keyed[lo.max(a + 1)..hi_r.max(a + 1)] {
                        let j = j as usize;
                        candidates += 1;
                        let dx = pos[j][0] - pi[0];
                        let dy = pos[j][1] - pi[1];
                        let d2 = dx * dx + dy * dy;
                        let sx = hi[0] + half[j][0];
                        let sy = hi[1] + half[j][1];
                        let sum = sx.max(sy) + clearance;
                        let cut = REPULSION_REACH * sum;
                        if d2 >= cut * cut {
                            continue;
                        }
                        pairs += 1;
                        let d = d2.sqrt();
                        let u = if d > 1e-9 {
                            let inv_d = 1.0 / d;
                            [dx * inv_d, dy * inv_d]
                        } else {
                            fallback_dir(i as u32, j as u32)
                        };
                        if s.repulsion > 0.0 {
                            let r = d / sum;
                            let t = 1.0 - r * (1.0 / REPULSION_REACH);
                            let q = r.max(0.25);
                            let mag = s.repulsion * t * t / (q * q);
                            scr.rep[i][0] -= mag * u[0];
                            scr.rep[i][1] -= mag * u[1];
                            scr.rep[j][0] += mag * u[0];
                            scr.rep[j][1] += mag * u[1];
                        }
                        let ox = sx + clearance - dx.abs();
                        let oy = sy + clearance - dy.abs();
                        if ox > 0.0 && oy > 0.0 {
                            if ox < oy {
                                let push = CLEARANCE_STIFFNESS * ox * if dx >= 0.0 { 1.0 } else { -1.0 };
                                scr.clr[i][0] -= push;
                                scr.clr[j][0] += push;
                            } else {
                                let push = CLEARANCE_STIFFNESS * oy * if dy >= 0.0 { 1.0 } else { -1.0 };
                                scr.clr[i][1] -= push;
                                scr.clr[j][1] += push;
                            }
                        }
                    }
                }
            }
            run = run_end;
        }
        scr.pairs = pairs;
        scr.candidates = candidates;
    }

    // Link springs, on edge-to-edge gaps (R25).
    let rest_gap = s.link_spacing.max(clearance);
    for &(i, j) in links {
        let (i, j) = (i as usize, j as usize);
        let dx = pos[j][0] - pos[i][0];
        let dy = pos[j][1] - pos[i][1];
        let d = (dx * dx + dy * dy).sqrt();
        if d <= 1e-9 {
            continue;
        }
        let u = [dx / d, dy / d];
        let rest = box_edge_distance(half[i], u) + box_edge_distance(half[j], u) + rest_gap;
        let f = LINK_STIFFNESS * (d - rest);
        scr.rep[i][0] += f * u[0];
        scr.rep[i][1] += f * u[1];
        scr.rep[j][0] -= f * u[0];
        scr.rep[j][1] -= f * u[1];
    }

    let soft = heat.sqrt();
    for i in 0..n {
        let mut a = [heat * scr.rep[i][0] + soft * scr.clr[i][0], heat * scr.rep[i][1] + soft * scr.clr[i][1]];
        let m = (a[0] * a[0] + a[1] * a[1]).sqrt();
        if m > MAX_ACC {
            a = [a[0] * MAX_ACC / m, a[1] * MAX_ACC / m];
        }
        acc[i] = a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(pos: &[V2], half: &[V2], links: &[(u32, u32)], s: &GraphLayout, heat: f64) -> Vec<V2> {
        let mut acc = Vec::new();
        let mut scr = LayoutScratch::default();
        layout_acc(s, heat, pos, half, links, &mut acc, &mut scr);
        acc
    }

    fn only_repulsion() -> GraphLayout {
        GraphLayout { centre_pull: 0.0, repulsion: 3_200.0, link_spacing: 110.0, clearance: 24.0, cooling: 0.48 }
    }

    #[test]
    fn repulsion_matches_the_table_of_05g() {
        // Two 320 × 96 cards side by side; the clearance push is out of the way past 344.
        let half = [[160.0, 48.0], [160.0, 48.0]];
        for (d, want) in [(344.0, 1_422.2), (430.0, 697.0), (600.0, 184.4)] {
            let acc = run(&[[0.0, 0.0], [d, 0.0]], &half, &[], &only_repulsion(), 1.0);
            assert!((acc[1][0] - want).abs() < 1.0, "at {d}: {} vs {want}", acc[1][0]);
            assert!((acc[0][0] + acc[1][0]).abs() < 1e-9, "equal and opposite");
        }
        let acc = run(&[[0.0, 0.0], [1_032.0, 0.0]], &half, &[], &only_repulsion(), 1.0);
        assert_eq!(acc[1][0], 0.0, "nothing from 1,032");
        // At 290 the boxes plus clearance overlap by 54 along x: repulsion 2,328 plus the push.
        let acc = run(&[[0.0, 0.0], [290.0, 0.0]], &half, &[], &only_repulsion(), 1.0);
        assert!((acc[1][0] - (2_328.0 + CLEARANCE_STIFFNESS * 54.0)).abs() < 2.0, "{}", acc[1][0]);
    }

    #[test]
    fn a_link_rests_at_the_edge_gap() {
        let s = GraphLayout { centre_pull: 0.0, repulsion: 0.0, link_spacing: 110.0, clearance: 24.0, cooling: 0.48 };
        let half = [[160.0, 48.0], [160.0, 48.0]];
        // Two 320-wide cards side by side rest 430 apart, centre to centre.
        let at_rest = run(&[[0.0, 0.0], [430.0, 0.0]], &half, &[(0, 1)], &s, 1.0);
        assert!(at_rest[0][0].abs() < 1e-9 && at_rest[1][0].abs() < 1e-9);
        // 400 apart: the gap is 80, 30 short of 110: pushed apart with 8 × 30.
        let close = run(&[[0.0, 0.0], [400.0, 0.0]], &half, &[(0, 1)], &s, 1.0);
        assert!((close[1][0] - 240.0).abs() < 1e-9 && (close[0][0] + 240.0).abs() < 1e-9);
        // Opening card A (it grows by 100 to the right) shortens the gap by exactly that much.
        let grown = run(&[[50.0, 0.0], [430.0 + 50.0, 0.0]], &[[210.0, 48.0], [160.0, 48.0]], &[(0, 1)], &s, 1.0);
        assert!((grown[1][0] - 8.0 * 50.0).abs() < 1e-9, "{}", grown[1][0]);
    }

    #[test]
    fn heat_scales_forces_and_the_clearance_by_its_root() {
        let s = only_repulsion();
        let half = [[160.0, 48.0], [160.0, 48.0]];
        let pos = [[0.0, 0.0], [300.0, 0.0]];
        let full = run(&pos, &half, &[], &s, 1.0);
        let quarter = run(&pos, &half, &[], &s, 0.25);
        // Repulsion at 300: r = 300/344.
        let r: f64 = 300.0 / 344.0;
        let rep = 3_200.0 * (1.0 - r / 3.0).powi(2) / (r * r);
        let clr = CLEARANCE_STIFFNESS * 44.0;
        assert!((full[1][0] - (rep + clr)).abs() < 1e-6);
        assert!((quarter[1][0] - (0.25 * rep + 0.5 * clr)).abs() < 1e-6);
        assert!(run(&pos, &half, &[], &s, 0.0).iter().all(|a| *a == [0.0, 0.0]), "cold: nothing");
    }

    #[test]
    fn cooling_reaches_zero_in_about_nine_and_a_half_seconds() {
        let mut g = Graph::new(1, GraphLayout::default());
        let mut steps = 0;
        while g.is_warm() {
            g.cool(1.0 / 120.0);
            steps += 1;
        }
        let secs = steps as f64 / 120.0;
        assert!((secs - 9.59).abs() < 0.02, "{secs}");
    }

    #[test]
    fn the_grid_finds_the_same_pairs_as_all_pairs() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let n = 300;
        let pos: Vec<V2> = (0..n).map(|_| [rnd() * 8_000.0 - 4_000.0, rnd() * 5_000.0 - 2_500.0]).collect();
        let half: Vec<V2> = (0..n).map(|_| [60.0 + rnd() * 150.0, 30.0 + rnd() * 60.0]).collect();
        let s = GraphLayout { centre_pull: 0.0, ..GraphLayout::default() };
        let got = run(&pos, &half, &[], &s, 1.0);
        // Brute force.
        let mut want = vec![[0.0f64; 2]; n];
        let mut clr = vec![[0.0f64; 2]; n];
        for i in 0..n {
            for j in (i + 1)..n {
                let (dx, dy) = (pos[j][0] - pos[i][0], pos[j][1] - pos[i][1]);
                let d = (dx * dx + dy * dy).sqrt();
                let (sx, sy) = (half[i][0] + half[j][0], half[i][1] + half[j][1]);
                let sum = sx.max(sy) + s.clearance;
                if d >= 3.0 * sum {
                    continue;
                }
                let r = d / sum;
                let mag = s.repulsion * (1.0 - r / 3.0).powi(2) / r.max(0.25).powi(2);
                for k in 0..2 {
                    let u = [dx / d, dy / d][k];
                    want[i][k] -= mag * u;
                    want[j][k] += mag * u;
                }
                let (ox, oy) = (sx + s.clearance - dx.abs(), sy + s.clearance - dy.abs());
                if ox > 0.0 && oy > 0.0 {
                    if ox < oy {
                        let p = CLEARANCE_STIFFNESS * ox * dx.signum();
                        clr[i][0] -= p;
                        clr[j][0] += p;
                    } else {
                        let p = CLEARANCE_STIFFNESS * oy * dy.signum();
                        clr[i][1] -= p;
                        clr[j][1] += p;
                    }
                }
            }
        }
        for i in 0..n {
            // A member's total is limited in magnitude (R49).
            let mut w = [want[i][0] + clr[i][0], want[i][1] + clr[i][1]];
            let m = (w[0] * w[0] + w[1] * w[1]).sqrt();
            if m > MAX_ACC {
                w = [w[0] * MAX_ACC / m, w[1] * MAX_ACC / m];
            }
            for k in 0..2 {
                assert!((got[i][k] - w[k]).abs() < 1e-6 * (1.0 + w[k].abs()), "member {i}: {} vs {}", got[i][k], w[k]);
            }
        }
    }

    #[test]
    fn cell_keys_sort_by_column_then_row() {
        let cells = [(-2i64, 5i64), (-2, -1), (-1, -3), (0, -1), (0, 0), (0, 1), (3, -7), (-5, 2_000_000)];
        for &(x, y) in &cells {
            assert_eq!(unkey(key(x, y)), (x, y));
        }
        let mut by_cell = cells.to_vec();
        by_cell.sort_unstable();
        let mut by_key = cells.to_vec();
        by_key.sort_unstable_by_key(|&(x, y)| key(x, y));
        assert_eq!(by_cell, by_key);
    }

    #[test]
    fn the_total_is_limited() {
        let s = GraphLayout { centre_pull: 100.0, ..GraphLayout::default() };
        let acc = run(&[[1.0e6, 0.0]], &[[10.0, 10.0]], &[], &s, 1.0);
        assert!((acc[0][0] + MAX_ACC).abs() < 1e-6);
    }

    #[test]
    fn links_are_undirected_and_counted_once() {
        let mut g = Graph::new(1, GraphLayout::default());
        g.set_members(vec![3, 5, 9]);
        assert!(g.rebuild_links(&[(5, 3), (3, 5), (9, 3), (9, 42), (5, 5)]));
        assert_eq!(g.links, vec![(0, 1), (0, 2)]);
    }
}
