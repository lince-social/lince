use crate::geom::V2;
use crate::graph::{LayoutScratch, Neighbours, layout_acc, weighted_layout_acc};
use lince_wire::{GraphLayout, Row};

const MIN_SHRINK: f64 = 0.8;
const MIN_NODES: usize = 24;
pub const COARSE_WORK: f64 = 12.0;
const COARSE_MIN: u32 = 20;
const COARSE_MAX: u32 = 300;
const COARSE_DONE: f64 = 0.02;
const DONE: f64 = 1.0;
const FIRST_STEP: f64 = 0.25;
const PROLONGED_STEP: f64 = 0.1;
const CONTACT_STIFFNESS: f64 = 25.0 * crate::graph::CLEARANCE_STIFFNESS;
const PROJECTION_GAP: f64 = 1.0;
const PROJECTION_LEFT: f64 = 0.05;
const PROJECTION_PASSES: u32 = 64;

const NONE: u32 = u32::MAX;

#[derive(Clone, Debug)]
pub struct Prelayout {
    rows: Vec<Row>,
    levels: Vec<Level>,
    at: usize,
    iters: u32,
    done: bool,
    heat: Vec<f64>,
    acc: Vec<V2>,
    orbit: crate::orbit::Forces,
    pub ran: Vec<u32>,
    pub projected: (u32, f64),
}

#[derive(Clone, Debug, Default)]
struct Level {
    pos: Vec<V2>,
    half: Vec<V2>,
    weight: Vec<f64>,
    movable: Vec<bool>,
    links: Vec<(u32, u32)>,
    link_weight: Vec<f64>,
    children: Vec<(u32, u32)>,
    offsets: Vec<(V2, V2)>,
    step: Vec<f64>,
    dir: Vec<V2>,
    largest: f64,
    cap: u32,
    near: Neighbours,
}

fn largest(half: &[V2]) -> f64 {
    half.iter().fold(1.0f64, |m, h| m.max(h[0]).max(h[1]))
}

fn fallback_dir(a: usize, b: usize) -> V2 {
    let k = ((a as u64).wrapping_mul(2_654_435_761) ^ (b as u64).wrapping_mul(40_503)) % 3_600;
    let t = k as f64 * (std::f64::consts::TAU / 3_600.0);
    [t.cos(), t.sin()]
}

impl Prelayout {
    #[expect(
        clippy::too_many_arguments,
        reason = "the members, their links, and the three settings of the hierarchy"
    )]
    pub fn new(
        rows: Vec<Row>,
        pos: Vec<V2>,
        half: Vec<V2>,
        movable: Vec<bool>,
        links: Vec<(u32, u32)>,
        clearance: f64,
        fine_cap: u32,
        coarse_work: f64,
    ) -> Prelayout {
        let n = pos.len();
        let mut l0 = Level {
            weight: vec![1.0; n],
            link_weight: vec![1.0; links.len()],
            pos,
            half,
            movable,
            links,
            ..Level::default()
        };
        l0.largest = largest(&l0.half);
        let mut levels = vec![l0];
        while coarse_work > 0.0
            && levels
                .last()
                .expect("level 0")
                .movable
                .iter()
                .filter(|&&m| m)
                .count()
                > MIN_NODES
        {
            match coarsen(levels.last().expect("level 0"), clearance) {
                Some(c) => levels.push(c),
                None => break,
            }
        }
        let coarsest = levels.len() - 1;
        for (k, lv) in levels.iter_mut().enumerate() {
            let m = lv.pos.len();
            lv.cap = if k == 0 {
                fine_cap.max(1)
            } else {
                ((coarse_work * n as f64 / m.max(1) as f64) as u32).clamp(COARSE_MIN, COARSE_MAX)
            };
            let first = if k == coarsest {
                FIRST_STEP
            } else {
                PROLONGED_STEP
            };
            lv.step = vec![first * lv.largest; m];
            lv.dir = vec![[0.0; 2]; m];
        }
        let ran = vec![0; levels.len()];
        Prelayout {
            rows,
            levels,
            at: coarsest,
            iters: 0,
            done: false,
            heat: Vec::new(),
            acc: Vec::new(),
            orbit: Default::default(),
            ran,
            projected: (0, 0.0),
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn positions(&self) -> &[V2] {
        &self.levels[0].pos
    }

    pub fn movable(&self) -> &[bool] {
        &self.levels[0].movable
    }

    pub fn done(&self) -> bool {
        self.done
    }

    pub fn resize(&mut self, row: Row, half: V2) -> bool {
        let Some(k) = self.rows.iter().position(|&r| r == row) else {
            return false;
        };
        self.levels[0].half[k] = half;
        self.levels[0].largest = largest(&self.levels[0].half);
        true
    }

    pub fn levels(&self) -> usize {
        self.levels.len()
    }

    pub fn iterate(&mut self, s: &GraphLayout, heat: f64, scr: &mut LayoutScratch) -> bool {
        if self.done {
            return true;
        }
        if let Some(cfg) = s.orbit {
            let level = &mut self.levels[0];
            self.acc.resize(level.pos.len(), [0.; 2]);
            self.heat.resize(level.pos.len(), 1.);
            for h in &mut self.heat {
                *h *= 0.92;
            }
            self.orbit
                .apply(cfg, &level.links, &level.pos, &mut self.acc, &self.heat);
            for (i, v) in self.acc.iter_mut().enumerate() {
                if level.movable[i] {
                    for k in 0..2 {
                        v[k] *= 0.7;
                        level.pos[i][k] += v[k];
                    }
                } else {
                    *v = [0.; 2];
                }
            }
            self.ran[0] += 1;
            self.done = self.ran[0] == crate::orbit::START_TICKS;
            return self.done;
        }
        let at = self.at;
        let lv = &mut self.levels[at];
        self.heat.clear();
        self.heat.resize(lv.pos.len(), heat);
        if at == 0 {
            layout_acc(
                s,
                &self.heat,
                &lv.pos,
                &lv.half,
                &lv.links,
                &mut self.acc,
                scr,
                &mut lv.near,
            );
        } else {
            weighted_layout_acc(
                s,
                &self.heat,
                &lv.pos,
                &lv.half,
                &lv.weight,
                &lv.links,
                &lv.link_weight,
                &mut self.acc,
                scr,
                &mut lv.near,
            );
        }
        lv.contacts(&mut self.acc, at > 0);
        let small = if at == 0 {
            DONE
        } else {
            COARSE_DONE * lv.largest
        };
        let moving = lv.advance(&self.acc, small);
        self.iters += 1;
        self.ran[at] += 1;
        if moving && self.iters < lv.cap {
            return false;
        }
        if at == 0 {
            self.projected = project(&mut self.levels[0], s.clearance, scr);
            self.done = true;
            return true;
        }
        let (finer, coarser) = self.levels.split_at_mut(at);
        prolong(&coarser[0], &mut finer[at - 1]);
        self.at -= 1;
        self.iters = 0;
        false
    }
}

impl Level {
    fn contacts(&self, acc: &mut [V2], weighted: bool) {
        for (i, j) in self.near.pairs() {
            let d = [
                self.pos[j][0] - self.pos[i][0],
                self.pos[j][1] - self.pos[i][1],
            ];
            let o = [
                self.half[i][0] + self.half[j][0] - d[0].abs(),
                self.half[i][1] + self.half[j][1] - d[1].abs(),
            ];
            if o[0] <= 0.0 || o[1] <= 0.0 {
                continue;
            }
            let k = usize::from(o[1] < o[0]);
            let sign = if d[k] > 0.0 || (d[k] == 0.0 && i < j) {
                1.0
            } else {
                -1.0
            };
            let push = CONTACT_STIFFNESS * o[k] * sign;
            let (wi, wj) = if weighted {
                (self.weight[i], self.weight[j])
            } else {
                (1.0, 1.0)
            };
            acc[i][k] -= push * wj;
            acc[j][k] += push * wi;
        }
    }

    fn advance(&mut self, acc: &[V2], small: f64) -> bool {
        let most = 2.0 * self.largest;
        let (mut total, mut movable) = (0.0f64, 0usize);
        for k in 0..self.pos.len() {
            if !self.movable[k] {
                continue;
            }
            movable += 1;
            let a = acc[k];
            let m = (a[0] * a[0] + a[1] * a[1]).sqrt();
            let mut step = self.step[k];
            if m <= 1e-12 {
                self.step[k] = step * 0.5;
                continue;
            }
            let u = [a[0] / m, a[1] / m];
            let last = self.dir[k];
            let turn = u[0] * last[0] + u[1] * last[1];
            if turn < 0.0 {
                step *= 0.5;
            } else if turn < 0.5 {
                step *= 0.8;
            } else if turn > 0.9 {
                step = (step * 1.2).min(most);
            }
            self.step[k] = step;
            self.dir[k] = u;
            total += step;
            if step < small {
                continue;
            }
            self.pos[k][0] += u[0] * step;
            self.pos[k][1] += u[1] * step;
        }
        total >= small * movable.max(1) as f64
    }

    fn project_pass(&mut self, clearance: f64, scr: &mut LayoutScratch) -> f64 {
        self.near
            .ensure(&self.pos, &self.half, clearance, &mut scr.keyed);
        let Level {
            near,
            pos,
            half,
            movable,
            ..
        } = self;
        let mut deepest = 0.0f64;
        for (i, j) in near.pairs() {
            let (mi, mj) = (movable[i], movable[j]);
            if !mi && !mj {
                continue;
            }
            let d = [pos[j][0] - pos[i][0], pos[j][1] - pos[i][1]];
            let o = [
                half[i][0] + half[j][0] + PROJECTION_GAP - d[0].abs(),
                half[i][1] + half[j][1] + PROJECTION_GAP - d[1].abs(),
            ];
            if o[0] <= 0.0 || o[1] <= 0.0 {
                continue;
            }
            let k = usize::from(o[1] < o[0]);
            deepest = deepest.max(o[k]);
            let sign = if d[k] > 0.0 || (d[k] == 0.0 && i < j) {
                1.0
            } else {
                -1.0
            };
            let (si, sj) = match (mi, mj) {
                (true, true) => (0.5, 0.5),
                (true, false) => (1.0, 0.0),
                _ => (0.0, 1.0),
            };
            pos[i][k] -= sign * o[k] * si;
            pos[j][k] += sign * o[k] * sj;
        }
        deepest
    }
}

fn coarsen(fine: &Level, clearance: f64) -> Option<Level> {
    let n = fine.pos.len();
    let mut first = vec![0u32; n + 1];
    for &(a, b) in &fine.links {
        first[a as usize + 1] += 1;
        first[b as usize + 1] += 1;
    }
    for k in 0..n {
        first[k + 1] += first[k];
    }
    let mut fill = first.clone();
    let mut adj = vec![(0u32, 0.0f64); 2 * fine.links.len()];
    for (l, &(a, b)) in fine.links.iter().enumerate() {
        let w = fine.link_weight[l];
        adj[fill[a as usize] as usize] = (b, w);
        fill[a as usize] += 1;
        adj[fill[b as usize] as usize] = (a, w);
        fill[b as usize] += 1;
    }
    let mut mate = vec![NONE; n];
    for u in 0..n {
        if mate[u] != NONE || !fine.movable[u] {
            continue;
        }
        let mut best: Option<(f64, u32)> = None;
        for &(v, w) in &adj[first[u] as usize..first[u + 1] as usize] {
            let vu = v as usize;
            if vu == u || mate[vu] != NONE || !fine.movable[vu] {
                continue;
            }
            let score = w / (fine.weight[u] * fine.weight[vu]);
            if best.is_none_or(|(bs, bv)| score > bs || (score == bs && v < bv)) {
                best = Some((score, v));
            }
        }
        if let Some((_, v)) = best {
            mate[u] = v;
            mate[v as usize] = u as u32;
        }
    }
    let mut parent = vec![NONE; n];
    let mut c = Level::default();
    for u in 0..n {
        if parent[u] != NONE {
            continue;
        }
        let id = c.pos.len() as u32;
        parent[u] = id;
        let v = mate[u];
        if v == NONE {
            c.pos.push(fine.pos[u]);
            c.half.push(fine.half[u]);
            c.weight.push(fine.weight[u]);
            c.movable.push(fine.movable[u]);
            c.children.push((u as u32, NONE));
            c.offsets.push(([0.0; 2], [0.0; 2]));
            continue;
        }
        let vu = v as usize;
        parent[vu] = id;
        let (hu, hv, c2) = (fine.half[u], fine.half[vu], 0.5 * clearance);
        let stacked = [hu[0].max(hv[0]), hu[1] + hv[1] + c2];
        let beside = [hu[0] + hv[0] + c2, hu[1].max(hv[1])];
        let ratio = |h: V2| (h[0] / h[1].max(1e-9)).max(h[1] / h[0].max(1e-9));
        let k = usize::from(ratio(stacked) <= ratio(beside));
        let half = if k == 1 { stacked } else { beside };
        let first = fine.pos[u][k] > fine.pos[vu][k]
            || (fine.pos[u][k] == fine.pos[vu][k] && fallback_dir(u, vu)[k] >= 0.0);
        let side = if first { 1.0 } else { -1.0 };
        let (mut ou, mut ov) = ([0.0; 2], [0.0; 2]);
        ou[k] = side * (half[k] - hu[k]);
        ov[k] = -side * (half[k] - hv[k]);
        c.pos.push([
            0.5 * (fine.pos[u][0] - ou[0] + fine.pos[vu][0] - ov[0]),
            0.5 * (fine.pos[u][1] - ou[1] + fine.pos[vu][1] - ov[1]),
        ]);
        c.half.push(half);
        c.weight.push(fine.weight[u] + fine.weight[vu]);
        c.movable.push(true);
        c.children.push((u as u32, v));
        c.offsets.push((ou, ov));
    }
    if c.pos.len() as f64 > MIN_SHRINK * n as f64 {
        return None;
    }
    let mut cl: Vec<((u32, u32), f64)> = fine
        .links
        .iter()
        .zip(&fine.link_weight)
        .filter_map(|(&(a, b), &w)| {
            let (pa, pb) = (parent[a as usize], parent[b as usize]);
            (pa != pb).then_some(((pa.min(pb), pa.max(pb)), w))
        })
        .collect();
    cl.sort_by_key(|e| e.0);
    for (pair, w) in cl {
        if c.links.last() == Some(&pair) {
            *c.link_weight.last_mut().expect("with its link") += w;
        } else {
            c.links.push(pair);
            c.link_weight.push(w);
        }
    }
    c.largest = largest(&c.half);
    Some(c)
}

fn prolong(coarse: &Level, fine: &mut Level) {
    for (c, &(u, v)) in coarse.children.iter().enumerate() {
        let p = coarse.pos[c];
        let (ou, ov) = coarse.offsets[c];
        fine.pos[u as usize] = [p[0] + ou[0], p[1] + ou[1]];
        if v != NONE {
            fine.pos[v as usize] = [p[0] + ov[0], p[1] + ov[1]];
        }
    }
}

fn project(lv: &mut Level, clearance: f64, scr: &mut LayoutScratch) -> (u32, f64) {
    let mut deepest = 0.0f64;
    for pass in 1..=PROJECTION_PASSES {
        deepest = lv.project_pass(clearance, scr);
        if deepest <= PROJECTION_LEFT {
            return (pass, deepest);
        }
    }
    (PROJECTION_PASSES, deepest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Neighbours;

    fn rnd(seed: &mut u64) -> f64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    fn graph(n: usize, seed: u64) -> (Vec<V2>, Vec<V2>, Vec<(u32, u32)>) {
        let mut s = seed;
        let pos: Vec<V2> = (0..n)
            .map(|_| {
                [
                    rnd(&mut s) * 8_000.0 - 4_000.0,
                    rnd(&mut s) * 5_000.0 - 2_500.0,
                ]
            })
            .collect();
        let half = vec![[140.0, 56.0]; n];
        let mut links = Vec::new();
        while links.len() < 2 * n {
            let a = (rnd(&mut s) * n as f64) as u32 % n as u32;
            let b = if links.len() < 8 * n / 5 {
                (a / 20) * 20 + (rnd(&mut s) * 20.0) as u32 % 20
            } else {
                (rnd(&mut s) * n as f64) as u32 % n as u32
            };
            let b = b.min(n as u32 - 1);
            if a != b {
                links.push((a.min(b), a.max(b)));
            }
        }
        links.sort_unstable();
        links.dedup();
        (pos, half, links)
    }

    #[test]
    fn the_weighted_law_with_unit_weights_is_r49s() {
        let (pos, half, links) = graph(300, 0x1234_5678);
        let s = GraphLayout::default();
        let heat = vec![0.15; pos.len()];
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let mut scr = LayoutScratch::default();
        layout_acc(
            &s,
            &heat,
            &pos,
            &half,
            &links,
            &mut a,
            &mut scr,
            &mut Neighbours::default(),
        );
        weighted_layout_acc(
            &s,
            &heat,
            &pos,
            &half,
            &vec![1.0; pos.len()],
            &links,
            &vec![1.0; links.len()],
            &mut b,
            &mut scr,
            &mut Neighbours::default(),
        );
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.map(f64::to_bits), y.map(f64::to_bits));
        }
    }

    #[test]
    fn a_weight_scales_what_a_node_gives_and_a_link_is_shared_by_its_ends_cards() {
        let s = GraphLayout {
            centre_pull: 0.0,
            ..GraphLayout::default()
        };
        let pos = [[0.0, 0.0], [500.0, 0.0]];
        let half = [[140.0, 56.0]; 2];
        let mut scr = LayoutScratch::default();
        let (mut one, mut w) = (Vec::new(), Vec::new());
        layout_acc(
            &s,
            &[1.0; 2],
            &pos,
            &half,
            &[],
            &mut one,
            &mut scr,
            &mut Neighbours::default(),
        );
        weighted_layout_acc(
            &s,
            &[1.0; 2],
            &pos,
            &half,
            &[3.0, 1.0],
            &[],
            &[],
            &mut w,
            &mut scr,
            &mut Neighbours::default(),
        );
        assert!(
            (w[0][0] - one[0][0]).abs() < 1e-9,
            "the light node pushes the heavy one as one card: {} {}",
            w[0][0],
            one[0][0]
        );
        assert!(
            (w[1][0] - 3.0 * one[1][0]).abs() < 1e-9,
            "the heavy node pushes as three cards"
        );
        let s = GraphLayout {
            centre_pull: 0.0,
            repulsion: 0.0,
            ..GraphLayout::default()
        };
        layout_acc(
            &s,
            &[1.0; 2],
            &pos,
            &half,
            &[(0, 1)],
            &mut one,
            &mut scr,
            &mut Neighbours::default(),
        );
        weighted_layout_acc(
            &s,
            &[1.0; 2],
            &pos,
            &half,
            &[3.0, 1.0],
            &[(0, 1)],
            &[2.0],
            &mut w,
            &mut scr,
            &mut Neighbours::default(),
        );
        assert!(
            (w[0][0] - one[0][0] * 2.0 / 3.0).abs() < 1e-9
                && (w[1][0] - one[1][0] * 2.0).abs() < 1e-9
        );
    }

    #[test]
    fn coarsening_merges_linked_pairs_and_keeps_the_cards_their_links_and_fixed_nodes() {
        let (pos, half, links) = graph(400, 0xfeed);
        let mut movable = vec![true; pos.len()];
        movable[3] = false;
        let p = Prelayout::new(
            (0..400).collect(),
            pos,
            half,
            movable,
            links.clone(),
            24.0,
            50,
            COARSE_WORK,
        );
        assert!(p.levels() >= 4, "{} levels", p.levels());
        for w in p.levels.windows(2) {
            let (fine, coarse) = (&w[0], &w[1]);
            assert!(
                (coarse.weight.iter().sum::<f64>() - fine.weight.iter().sum::<f64>()).abs() < 1e-9,
                "every card counted once"
            );
            assert!(coarse.pos.len() as f64 <= 0.8 * fine.pos.len() as f64);
            let inside: f64 = fine
                .links
                .iter()
                .zip(&fine.link_weight)
                .filter(|(l, _)| {
                    coarse
                        .children
                        .iter()
                        .any(|&(a, b)| (a, b) == (l.0, l.1) || (b, a) == (l.0, l.1))
                })
                .map(|(_, w)| w)
                .sum();
            assert!(
                (coarse.link_weight.iter().sum::<f64>() + inside
                    - fine.link_weight.iter().sum::<f64>())
                .abs()
                    < 1e-9
            );
            for (k, &(a, b)) in coarse.children.iter().enumerate() {
                if b != NONE {
                    assert!(
                        fine.movable[a as usize] && fine.movable[b as usize] && coarse.movable[k]
                    );
                    let (oa, ob) = coarse.offsets[k];
                    let (ha, hb, h) =
                        (fine.half[a as usize], fine.half[b as usize], coarse.half[k]);
                    for (o, hc) in [(oa, ha), (ob, hb)] {
                        assert!(
                            o[0].abs() + hc[0] <= h[0] + 1e-9 && o[1].abs() + hc[1] <= h[1] + 1e-9,
                            "a child outside its node's box"
                        );
                    }
                    let gap = ((oa[0] - ob[0]).abs() - ha[0] - hb[0])
                        .max((oa[1] - ob[1]).abs() - ha[1] - hb[1]);
                    assert!((gap - 24.0).abs() < 1e-9, "children {gap} apart");
                }
            }
        }
        let fixed = p.levels[1]
            .children
            .iter()
            .position(|&(a, _)| a == 3)
            .expect("the fixed card carried over");
        assert_eq!(p.levels[1].children[fixed].1, NONE);
        assert!(!p.levels[1].movable[fixed]);
    }

    fn spiral(n: usize) -> Vec<V2> {
        let c = (3.0 * 304.0 * 136.0 / std::f64::consts::PI).sqrt();
        (0..n)
            .map(|k| {
                let (r, a) = (
                    c * (k as f64 + 0.5).sqrt(),
                    k as f64 * 2.399_963_229_728_653,
                );
                [r * a.cos(), r * a.sin()]
            })
            .collect()
    }

    fn run_to_end(p: &mut Prelayout) -> u32 {
        let mut scr = LayoutScratch::default();
        let mut n = 0;
        while !p.iterate(&GraphLayout::default(), 1.0, &mut scr) {
            n += 1;
            assert!(n < 10_000);
        }
        n
    }

    fn deepest_overlap(pos: &[V2], half: &[V2]) -> f64 {
        let mut deepest = 0.0f64;
        for k in 0..pos.len() {
            for j in (k + 1)..pos.len() {
                let ox = half[k][0] + half[j][0] - (pos[k][0] - pos[j][0]).abs();
                let oy = half[k][1] + half[j][1] - (pos[k][1] - pos[j][1]).abs();
                if ox > 0.0 && oy > 0.0 {
                    deepest = deepest.max(ox.min(oy));
                }
            }
        }
        deepest
    }

    #[test]
    fn the_layout_converges_from_the_stages_seeds_and_leaves_no_overlap() {
        let (_, half, links) = graph(500, 0xabcd);
        let mut p = Prelayout::new(
            (0..500).collect(),
            spiral(500),
            half.clone(),
            vec![true; 500],
            links,
            24.0,
            100,
            COARSE_WORK,
        );
        run_to_end(&mut p);
        assert!(
            p.ran[0] <= 100 && p.levels() > 3,
            "level 0 within its cap, on top of coarser levels: {:?}",
            p.ran
        );
        let deepest = deepest_overlap(p.positions(), &half);
        assert!(
            deepest < 16.0,
            "deepest overlap left {deepest:.2} (projection {:?})",
            p.projected
        );
    }

    #[test]
    fn a_fixed_card_never_moves_and_the_others_make_room_for_it() {
        let (_, half, links) = graph(300, 0x5151);
        let seeds = spiral(300);
        let movable: Vec<bool> = (0..300).map(|k| k % 30 != 7).collect();
        let mut p = Prelayout::new(
            (0..300).collect(),
            seeds.clone(),
            half.clone(),
            movable.clone(),
            links,
            24.0,
            100,
            COARSE_WORK,
        );
        run_to_end(&mut p);
        for k in 0..300 {
            if !movable[k] {
                assert_eq!(p.positions()[k], seeds[k], "card {k} is fixed");
            }
        }
        let deepest = deepest_overlap(p.positions(), &half);
        assert!(deepest < 16.0, "deepest overlap left {deepest:.2}");
    }

    #[test]
    fn the_same_inputs_give_the_same_layout() {
        let run = || {
            let (pos, half, links) = graph(300, 0x77);
            let mut p = Prelayout::new(
                (0..300).collect(),
                pos,
                half,
                vec![true; 300],
                links,
                24.0,
                100,
                COARSE_WORK,
            );
            let mut scr = LayoutScratch::default();
            while !p.iterate(&GraphLayout::default(), 1.0, &mut scr) {}
            p.positions()
                .iter()
                .map(|q| q.map(f64::to_bits))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }
}
