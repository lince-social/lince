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
//! Each member has its own heat (D-37): a global cause warms all on the Area's rate; a local
//! one warms the cards around it, held at 1 for a while after a size change, then fading within
//! a second once its card is clear of its neighbours (D-38, D-40, D-43). How the engine
//! integrates these accelerations — the limits on acceleration and speed — is the world's (D-39).
//!
//! Neighbours come from a list kept across steps (a Verlet list, [`Neighbours`]): the pairs within
//! reach plus a skin, found through a uniform grid whose cell is the largest reach plus the skin,
//! so only the 3 × 3 cells around a member hold its neighbours. The grid is walked again only when
//! two members together may have moved more than the skin, or the members, their sizes or the
//! clearance changed; every step each listed pair is weighed exactly, so the forces are R49's
//! whatever the list's age. Iteration order is fixed (cells in key order, members by index), so
//! the sums are the same on every run (Y2).

use crate::geom::{V2, box_edge_distance};
use lince_wire::{AreaId, GraphLayout, Row};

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
/// The neighbour list's skin, as a fraction of the largest pair reach (DECISIONS.md D-32).
pub const SKIN: f64 = 0.1;
/// A local warmth falls from 1 to the cut-off within this many seconds once its hold is over
/// (D-38, D-40).
pub const LOCAL_REST: f64 = 1.0;
/// A card's size, scale or Record changing holds the cards around it at full heat this long
/// before their warmth fades: time for the spacing around the card to be restored (D-40).
pub const SIZE_HOLD: f64 = 0.75;

/// How a member's heat falls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fade {
    /// On the Area's cooling rate (R49): a global cause.
    Area,
    /// After its hold, to the cut-off within [`LOCAL_REST`] (a local cause: D-37, D-38, D-40).
    /// The card's damping rises as the warmth fades and stays raised once the heat is cut,
    /// until the card sleeps (D-41).
    Local,
}

/// One graph layout.
#[derive(Clone, Debug)]
pub struct Graph {
    pub area: AreaId,
    pub settings: GraphLayout,
    /// Each member's heat, aligned with `members`: 1 after a disturbance that reached it,
    /// falling to 0 (D-37: a local cause warms only the cards around it).
    pub heat: Vec<f64>,
    /// How each member's heat falls.
    pub fade: Vec<Fade>,
    /// Seconds a member's local warmth stays at full heat before it fades (D-40).
    pub hold: Vec<f64>,
    /// Sorted.
    pub members: Vec<Row>,
    /// Pairs of member indices, `i < j`, sorted, each link once.
    pub links: Vec<(u32, u32)>,
    /// Membership must be recomputed.
    pub dirty: bool,
    /// Pairs of members that may be within repulsion reach.
    pub near: Neighbours,
}

impl Graph {
    pub fn new(area: AreaId, settings: GraphLayout) -> Graph {
        Graph {
            area,
            settings: sanitize(settings),
            heat: Vec::new(),
            fade: Vec::new(),
            hold: Vec::new(),
            members: Vec::new(),
            links: Vec::new(),
            dirty: true,
            near: Neighbours::default(),
        }
    }

    /// Every member back to full heat, cooling on the Area's rate (a global cause: D-37).
    pub fn restart(&mut self) {
        self.restart_at(1.0);
    }

    /// Every member at heat `h`, cooling on the Area's rate (a batch's anneal after its
    /// pre-layout starts low: D-45).
    pub fn restart_at(&mut self, h: f64) {
        self.heat.fill(h);
        self.fade.fill(Fade::Area);
        self.hold.fill(0.0);
    }

    /// These members back to full heat (a local cause: D-37), held there `hold` seconds and then
    /// fading within [`LOCAL_REST`] (D-38, D-40). A longer hold already running is kept.
    pub fn restart_members(&mut self, members: &[usize], hold: f64) {
        for &k in members {
            if let Some(h) = self.heat.get_mut(k) {
                let longer = if self.fade[k] == Fade::Local && *h > 0.0 {
                    self.hold[k].max(hold)
                } else {
                    hold
                };
                *h = 1.0;
                self.fade[k] = Fade::Local;
                self.hold[k] = longer;
            }
        }
    }

    pub fn is_warm(&self) -> bool {
        self.heat.iter().any(|&h| h > 0.0)
    }

    /// The warmest member's heat.
    pub fn max_heat(&self) -> f64 {
        self.heat.iter().fold(0.0, |m, &h| m.max(h))
    }

    /// Members with some heat.
    pub fn warm_members(&self) -> usize {
        self.heat.iter().filter(|&&h| h > 0.0).count()
    }

    /// One step of cooling: the Area's rate; a local warmth, once its hold is over, at the rate
    /// that reaches the cut-off within [`LOCAL_REST`] (or the Area's, if faster) — but on the
    /// Area's rate while the member's card overlaps a neighbour (`overlapped`, by member), so
    /// that R49's own cooling, the load falling with the heat and the clearance push only with
    /// its square root, parts them before the warmth lets go (D-43).
    pub fn cool(&mut self, dt: f64, overlapped: &[bool]) {
        let f = (-self.settings.cooling * dt).exp();
        let fl = (-(1.0 / HEAT_FLOOR).ln() / LOCAL_REST * dt).exp().min(f);
        for k in 0..self.heat.len() {
            let h = &mut self.heat[k];
            if *h <= 0.0 {
                continue;
            }
            match self.fade[k] {
                Fade::Area => *h *= f,
                Fade::Local if self.hold[k] > 0.0 => self.hold[k] = (self.hold[k] - dt).max(0.0),
                Fade::Local if overlapped.get(k).copied().unwrap_or(false) => *h *= f,
                Fade::Local => *h *= fl,
            }
            if *h < HEAT_FLOOR {
                *h = 0.0;
            }
        }
    }

    /// The extra damping a member's warmth asks for (D-41): none while it is held at full heat,
    /// cools on the Area's rate or its card overlaps a neighbour; rising to `rise` as a local
    /// warmth fades, and `rise` once it is cut, until the card sleeps (the caller then calls
    /// [`Self::forget_fade`]).
    pub fn fade_damping(&self, k: usize, rise: f64, overlapped: bool) -> f64 {
        match self.fade[k] {
            Fade::Local if self.hold[k] <= 0.0 && !overlapped => rise * (1.0 - self.heat[k]),
            _ => 0.0,
        }
    }

    /// Whether any member's heat fades locally (warm or just cut).
    pub fn any_local(&self) -> bool {
        self.fade.contains(&Fade::Local)
    }

    /// A member whose local warmth was cut and whose card now sleeps: back to the Area's
    /// schedule, so nothing about it is special when it is woken by anything else.
    pub fn forget_fade(&mut self, k: usize) {
        if self.heat[k] <= 0.0 {
            self.fade[k] = Fade::Area;
            self.hold[k] = 0.0;
        }
    }

    /// Replaces the member set. Returns whether it changed. Members that stay keep their heat;
    /// new ones start cold (the caller restarts as the cause says).
    pub fn set_members(&mut self, members: Vec<Row>) -> bool {
        self.dirty = false;
        if members == self.members {
            return false;
        }
        let kept: Vec<Option<usize>> = members
            .iter()
            .map(|r| self.members.binary_search(r).ok())
            .collect();
        self.heat = kept
            .iter()
            .map(|k| k.map_or(0.0, |i| self.heat[i]))
            .collect();
        self.fade = kept
            .iter()
            .map(|k| k.map_or(Fade::Area, |i| self.fade[i]))
            .collect();
        self.hold = kept
            .iter()
            .map(|k| k.map_or(0.0, |i| self.hold[i]))
            .collect();
        self.members = members;
        self.near.invalidate();
        true
    }

    /// The links whose two ends are members, as member indices, each once (R49: undirected).
    pub fn rebuild_links(&mut self, world_links: &[(Row, Row)]) -> bool {
        let mut links: Vec<(u32, u32)> = Vec::with_capacity(world_links.len());
        for &(a, b) in world_links {
            if let (Ok(i), Ok(j)) = (
                self.members.binary_search(&a),
                self.members.binary_search(&b),
            ) && i != j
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
    pub(crate) keyed: Vec<(i64, u32)>,
    rep: Vec<V2>,
    clr: Vec<V2>,
    /// Pairs within repulsion reach in the last pass.
    pub pairs: u64,
    /// Pairs weighed in the last pass (the neighbour list's length).
    pub candidates: u64,
    /// Whether the last pass built its neighbour list.
    pub built: bool,
}

/// The pairs of a layout's members that may be within repulsion reach, kept across steps (a
/// Verlet list). Built through the uniform grid with every pair's reach grown by a skin; it holds
/// while no two members together have moved more than the skin since, and while the members,
/// their sizes and the clearance are those it was built for: a pair outside it cannot have come
/// within reach.
#[derive(Clone, Debug, Default)]
pub struct Neighbours {
    valid: bool,
    /// Positions, half-sizes and clearance when built.
    at: Vec<V2>,
    half: Vec<V2>,
    clearance: f64,
    skin: f64,
    /// Members in cell order; member `order[a]`'s partners are `partner[first[a]..first[a + 1]]`,
    /// each pair once.
    order: Vec<u32>,
    first: Vec<u32>,
    partner: Vec<u32>,
    /// Times built.
    pub builds: u64,
}

impl Neighbours {
    /// Forgets the list (the members changed).
    pub fn invalidate(&mut self) {
        self.valid = false;
    }

    /// Pairs listed.
    pub fn len(&self) -> usize {
        self.partner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.partner.is_empty()
    }

    /// Rebuilds the list if a pair outside it may have come within reach (as the force pass
    /// does): for passes over the pairs other than the forces (a pre-layout's overlap
    /// projection, D-46).
    pub(crate) fn ensure(
        &mut self,
        pos: &[V2],
        half: &[V2],
        clearance: f64,
        keyed: &mut Vec<(i64, u32)>,
    ) {
        if self.stale(pos, half, clearance) {
            self.build(pos, half, clearance, keyed);
        }
    }

    /// Every listed pair `(i, j)` once, in the list's fixed order.
    pub(crate) fn pairs(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.order.iter().enumerate().flat_map(move |(a, &i)| {
            self.partner[self.first[a] as usize..self.first[a + 1] as usize]
                .iter()
                .map(move |&j| (i as usize, j as usize))
        })
    }

    fn stale(&self, pos: &[V2], half: &[V2], clearance: f64) -> bool {
        if !self.valid
            || clearance != self.clearance
            || pos.len() != self.at.len()
            || half != self.half.as_slice()
        {
            return true;
        }
        let (mut m1, mut m2) = (0.0f64, 0.0f64);
        for (p, q) in pos.iter().zip(&self.at) {
            let (dx, dy) = (p[0] - q[0], p[1] - q[1]);
            let d2 = dx * dx + dy * dy;
            if d2 > m2 {
                if d2 > m1 {
                    m2 = m1;
                    m1 = d2;
                } else {
                    m2 = d2;
                }
            }
        }
        m1.sqrt() + m2.sqrt() > self.skin
    }

    fn build(&mut self, pos: &[V2], half: &[V2], clearance: f64, keyed: &mut Vec<(i64, u32)>) {
        let n = pos.len();
        let max_half = half.iter().fold(0.0f64, |m, h| m.max(h[0]).max(h[1]));
        let reach = REPULSION_REACH * (2.0 * max_half + clearance);
        self.skin = SKIN * reach;
        let cell = (reach + self.skin).max(1.0);
        let inv = 1.0 / cell;
        keyed.clear();
        for (i, p) in pos.iter().enumerate() {
            keyed.push((
                key((p[0] * inv).floor() as i64, (p[1] * inv).floor() as i64),
                i as u32,
            ));
        }
        keyed.sort_unstable();
        self.order.clear();
        self.first.clear();
        self.partner.clear();
        let mut run = 0;
        while run < n {
            let k0 = keyed[run].0;
            let mut run_end = run + 1;
            while run_end < n && keyed[run_end].0 == k0 {
                run_end += 1;
            }
            let (cx, cy) = unkey(k0);
            let mut ranges = [(0usize, 0usize); 3];
            for (r, dx) in (-1..=1).enumerate() {
                let lo = keyed.partition_point(|e| e.0 < key(cx + dx, cy - 1));
                let hi = keyed.partition_point(|e| e.0 <= key(cx + dx, cy + 1));
                ranges[r] = (lo, hi);
            }
            for a in run..run_end {
                let i = keyed[a].1 as usize;
                self.order.push(i as u32);
                self.first.push(self.partner.len() as u32);
                let (pi, hi) = (pos[i], half[i]);
                for &(lo, hi_r) in &ranges {
                    for &(_, j) in &keyed[lo.max(a + 1)..hi_r.max(a + 1)] {
                        let ju = j as usize;
                        let dx = pos[ju][0] - pi[0];
                        let dy = pos[ju][1] - pi[1];
                        let sum = (hi[0] + half[ju][0]).max(hi[1] + half[ju][1]) + clearance;
                        let lim = REPULSION_REACH * sum + self.skin;
                        if dx * dx + dy * dy < lim * lim {
                            self.partner.push(j);
                        }
                    }
                }
            }
            run = run_end;
        }
        self.first.push(self.partner.len() as u32);
        self.at.clear();
        self.at.extend_from_slice(pos);
        self.half.clear();
        self.half.extend_from_slice(half);
        self.clearance = clearance;
        self.valid = true;
        self.builds += 1;
    }
}

/// Packs a cell so that keys sort by (x cell, y cell): the y index's sign bit is flipped, which
/// maps signed order onto unsigned order in the low half.
#[inline]
fn key(cx: i64, cy: i64) -> i64 {
    (cx << 32) | ((cy as i32 as u32) ^ 0x8000_0000) as i64
}

#[inline]
fn unkey(k: i64) -> (i64, i64) {
    (
        k >> 32,
        (((k & 0xffff_ffff) as u32) ^ 0x8000_0000) as i32 as i64,
    )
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
#[expect(
    clippy::too_many_arguments,
    reason = "the kernel's inputs: settings, heat, members, links, and its three kinds of memory"
)]
pub fn layout_acc(
    s: &GraphLayout,
    heat: &[f64],
    pos: &[V2],
    half: &[V2],
    links: &[(u32, u32)],
    acc: &mut Vec<V2>,
    scr: &mut LayoutScratch,
    near: &mut Neighbours,
) {
    forces::<false>(s, heat, pos, half, &[], links, &[], acc, scr, near);
}

/// The same law on a coarse level of a batch's pre-layout (DECISIONS.md D-46): node `i` stands
/// for `weight[i]` cards, so another node pushes it as that node's cards would (× its weight),
/// and a link of weight `w` pulls each end by `w ÷` the end's weight (its cards share the pull).
/// With every weight 1 it is [`layout_acc`] exactly.
#[expect(
    clippy::too_many_arguments,
    reason = "the kernel's inputs, with the weights of a coarse level"
)]
pub fn weighted_layout_acc(
    s: &GraphLayout,
    heat: &[f64],
    pos: &[V2],
    half: &[V2],
    weight: &[f64],
    links: &[(u32, u32)],
    link_weight: &[f64],
    acc: &mut Vec<V2>,
    scr: &mut LayoutScratch,
    near: &mut Neighbours,
) {
    debug_assert!(weight.len() == pos.len() && link_weight.len() == links.len());
    forces::<true>(
        s,
        heat,
        pos,
        half,
        weight,
        links,
        link_weight,
        acc,
        scr,
        near,
    );
}

/// R49's forces; `W`: node and link weights apply (a pre-layout's coarse level). Unweighted, a
/// weight is the constant 1, whose products the compiler removes (`x × 1.0` is exact).
#[expect(clippy::too_many_arguments, reason = "the kernel's inputs")]
#[inline(always)]
fn forces<const W: bool>(
    s: &GraphLayout,
    heat: &[f64],
    pos: &[V2],
    half: &[V2],
    weight: &[f64],
    links: &[(u32, u32)],
    link_weight: &[f64],
    acc: &mut Vec<V2>,
    scr: &mut LayoutScratch,
    near: &mut Neighbours,
) {
    let n = pos.len();
    acc.clear();
    acc.resize(n, [0.0, 0.0]);
    scr.pairs = 0;
    scr.candidates = 0;
    scr.built = false;
    if n == 0 || heat.iter().all(|&h| h <= 0.0) {
        return;
    }
    scr.rep.clear();
    scr.rep.resize(n, [0.0, 0.0]);
    scr.clr.clear();
    scr.clr.resize(n, [0.0, 0.0]);
    let clearance = s.clearance;

    for i in 0..n {
        scr.rep[i] = [-pos[i][0] * s.centre_pull, -pos[i][1] * s.centre_pull];
    }

    if s.repulsion > 0.0 || clearance > 0.0 {
        if near.stale(pos, half, clearance) {
            near.build(pos, half, clearance, &mut scr.keyed);
            scr.built = true;
        }
        let rr = s.repulsion * (1.0 / 9.0);
        let mut pairs = 0u64;
        let (rep, clr) = (&mut scr.rep, &mut scr.clr);
        for (a, &i) in near.order.iter().enumerate() {
            let i = i as usize;
            let (pi, hi) = (pos[i], half[i]);
            let wi = if W { weight[i] } else { 1.0 };
            let cold_i = heat[i] <= 0.0;
            let (mut ri, mut ci) = ([0.0f64; 2], [0.0f64; 2]);
            for &j in &near.partner[near.first[a] as usize..near.first[a + 1] as usize] {
                let j = j as usize;
                if cold_i && heat[j] <= 0.0 {
                    continue;
                }
                let wj = if W { weight[j] } else { 1.0 };
                let dx = pos[j][0] - pi[0];
                let dy = pos[j][1] - pi[1];
                let d2 = dx * dx + dy * dy;
                let sx = hi[0] + half[j][0];
                let sy = hi[1] + half[j][1];
                let sum = sx.max(sy) + clearance;
                let cut = REPULSION_REACH * sum;
                let inside = d2 < cut * cut;
                pairs += u64::from(inside);
                let w = f64::from(u8::from(inside));
                let f = if d2 > 1e-18 {
                    let d = d2.sqrt();
                    let de = d.max(0.25 * sum);
                    let t = cut - d;
                    let k = w * rr * t * t / (de * de * d);
                    [k * dx, k * dy]
                } else {
                    let u = fallback_dir(i as u32, j as u32);
                    let m = w * 16.0 * s.repulsion;
                    [m * u[0], m * u[1]]
                };
                ri[0] -= wj * f[0];
                ri[1] -= wj * f[1];
                rep[j][0] += wi * f[0];
                rep[j][1] += wi * f[1];
                let ox = sx + clearance - dx.abs();
                let oy = sy + clearance - dy.abs();
                if ox > 0.0 && oy > 0.0 {
                    if ox < oy {
                        let push = CLEARANCE_STIFFNESS * ox * if dx >= 0.0 { 1.0 } else { -1.0 };
                        ci[0] -= wj * push;
                        clr[j][0] += wi * push;
                    } else {
                        let push = CLEARANCE_STIFFNESS * oy * if dy >= 0.0 { 1.0 } else { -1.0 };
                        ci[1] -= wj * push;
                        clr[j][1] += wi * push;
                    }
                }
            }
            rep[i][0] += ri[0];
            rep[i][1] += ri[1];
            clr[i][0] += ci[0];
            clr[i][1] += ci[1];
        }
        scr.pairs = pairs;
        scr.candidates = near.len() as u64;
    }

    let rest_gap = s.link_spacing.max(clearance);
    for (l, &(i, j)) in links.iter().enumerate() {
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
        let (fi, fj) = if W {
            (
                f * link_weight[l] / weight[i],
                f * link_weight[l] / weight[j],
            )
        } else {
            (f, f)
        };
        scr.rep[i][0] += fi * u[0];
        scr.rep[i][1] += fi * u[1];
        scr.rep[j][0] -= fj * u[0];
        scr.rep[j][1] -= fj * u[1];
    }

    for i in 0..n {
        let (h, soft) = (heat[i], heat[i].sqrt());
        let mut a = [
            h * scr.rep[i][0] + soft * scr.clr[i][0],
            h * scr.rep[i][1] + soft * scr.clr[i][1],
        ];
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
        layout_acc(
            s,
            &vec![heat; pos.len()],
            pos,
            half,
            links,
            &mut acc,
            &mut scr,
            &mut Neighbours::default(),
        );
        acc
    }

    fn only_repulsion() -> GraphLayout {
        GraphLayout {
            centre_pull: 0.0,
            repulsion: 3_200.0,
            link_spacing: 110.0,
            clearance: 24.0,
            cooling: 0.48,
        }
    }

    #[test]
    fn repulsion_matches_the_table_of_05g() {
        let half = [[160.0, 48.0], [160.0, 48.0]];
        for (d, want) in [(344.0, 1_422.2), (430.0, 697.0), (600.0, 184.4)] {
            let acc = run(&[[0.0, 0.0], [d, 0.0]], &half, &[], &only_repulsion(), 1.0);
            assert!(
                (acc[1][0] - want).abs() < 1.0,
                "at {d}: {} vs {want}",
                acc[1][0]
            );
            assert!((acc[0][0] + acc[1][0]).abs() < 1e-9, "equal and opposite");
        }
        let acc = run(
            &[[0.0, 0.0], [1_032.0, 0.0]],
            &half,
            &[],
            &only_repulsion(),
            1.0,
        );
        assert_eq!(acc[1][0], 0.0, "nothing from 1,032");
        let acc = run(
            &[[0.0, 0.0], [290.0, 0.0]],
            &half,
            &[],
            &only_repulsion(),
            1.0,
        );
        assert!(
            (acc[1][0] - (2_328.0 + CLEARANCE_STIFFNESS * 54.0)).abs() < 2.0,
            "{}",
            acc[1][0]
        );
    }

    #[test]
    fn a_link_rests_at_the_edge_gap() {
        let s = GraphLayout {
            centre_pull: 0.0,
            repulsion: 0.0,
            link_spacing: 110.0,
            clearance: 24.0,
            cooling: 0.48,
        };
        let half = [[160.0, 48.0], [160.0, 48.0]];
        let at_rest = run(&[[0.0, 0.0], [430.0, 0.0]], &half, &[(0, 1)], &s, 1.0);
        assert!(at_rest[0][0].abs() < 1e-9 && at_rest[1][0].abs() < 1e-9);
        let close = run(&[[0.0, 0.0], [400.0, 0.0]], &half, &[(0, 1)], &s, 1.0);
        assert!((close[1][0] - 240.0).abs() < 1e-9 && (close[0][0] + 240.0).abs() < 1e-9);
        let grown = run(
            &[[50.0, 0.0], [430.0 + 50.0, 0.0]],
            &[[210.0, 48.0], [160.0, 48.0]],
            &[(0, 1)],
            &s,
            1.0,
        );
        assert!((grown[1][0] - 8.0 * 50.0).abs() < 1e-9, "{}", grown[1][0]);
    }

    #[test]
    fn heat_scales_forces_and_the_clearance_by_its_root() {
        let s = only_repulsion();
        let half = [[160.0, 48.0], [160.0, 48.0]];
        let pos = [[0.0, 0.0], [300.0, 0.0]];
        let full = run(&pos, &half, &[], &s, 1.0);
        let quarter = run(&pos, &half, &[], &s, 0.25);
        let r: f64 = 300.0 / 344.0;
        let rep = 3_200.0 * (1.0 - r / 3.0).powi(2) / (r * r);
        let clr = CLEARANCE_STIFFNESS * 44.0;
        assert!((full[1][0] - (rep + clr)).abs() < 1e-6);
        assert!((quarter[1][0] - (0.25 * rep + 0.5 * clr)).abs() < 1e-6);
        assert!(
            run(&pos, &half, &[], &s, 0.0)
                .iter()
                .all(|a| *a == [0.0, 0.0]),
            "cold: nothing"
        );
    }

    #[test]
    fn cooling_reaches_zero_in_about_nine_and_a_half_seconds() {
        let mut g = Graph::new(1, GraphLayout::default());
        let mut steps = 0;
        g.set_members(vec![1]);
        g.restart();
        while g.is_warm() {
            g.cool(1.0 / 120.0, &[]);
            steps += 1;
        }
        let secs = steps as f64 / 120.0;
        assert!((secs - 9.59).abs() < 0.02, "{secs}");
    }

    #[test]
    fn a_local_warmth_holds_then_fades_within_a_second_and_asks_for_rising_damping() {
        let mut g = Graph::new(1, GraphLayout::default());
        g.set_members(vec![1, 2, 3]);
        let dt = 1.0 / 120.0;
        g.restart_members(&[0], SIZE_HOLD);
        g.restart_members(&[1], 0.0);
        g.heat[2] = 1.0;
        assert_eq!(
            g.fade_damping(0, 16.0, false),
            0.0,
            "held at full heat: the world's damping"
        );
        assert_eq!(g.fade_damping(1, 16.0, false), 0.0, "full heat: none yet");
        let (mut held, mut gone, mut half) = (0, [0usize; 2], 0.0);
        for step in 1..=400 {
            g.cool(dt, &[]);
            if g.heat[0] == 1.0 {
                held = step;
            }
            for k in 0..2 {
                if g.heat[k] == 0.0 && gone[k] == 0 {
                    gone[k] = step;
                }
            }
            if step == 60 {
                half = g.fade_damping(1, 16.0, false);
            }
        }
        assert!(
            (held as f64 * dt - SIZE_HOLD).abs() < 2.0 * dt,
            "held {held} steps"
        );
        assert!(
            ((gone[0] - held) as f64 * dt - LOCAL_REST).abs() < 2.0 * dt,
            "faded {} steps after the hold",
            gone[0] - held
        );
        assert!(
            (gone[1] as f64 * dt - LOCAL_REST).abs() < 2.0 * dt,
            "a drag's: {} steps",
            gone[1]
        );
        assert!(
            half > 12.0 && half < 16.0,
            "half a second into the fade the heat is 0.1: {half}"
        );
        assert_eq!(
            g.fade_damping(1, 16.0, false),
            16.0,
            "cut: the full rise until the card sleeps"
        );
        assert!(
            g.heat[2] > 0.0 && g.fade_damping(2, 16.0, false) == 0.0,
            "the Area's rate: no rise"
        );
        g.restart_members(&[0], SIZE_HOLD);
        g.restart_members(&[0], 0.0);
        assert_eq!(g.hold[0], SIZE_HOLD);
        g.forget_fade(1);
        assert_eq!(
            (g.fade[1], g.fade_damping(1, 16.0, false)),
            (Fade::Area, 0.0)
        );
        assert!(g.any_local(), "member 0 still fades locally");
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
        let pos: Vec<V2> = (0..n)
            .map(|_| [rnd() * 8_000.0 - 4_000.0, rnd() * 5_000.0 - 2_500.0])
            .collect();
        let half: Vec<V2> = (0..n)
            .map(|_| [60.0 + rnd() * 150.0, 30.0 + rnd() * 60.0])
            .collect();
        let s = GraphLayout {
            centre_pull: 0.0,
            ..GraphLayout::default()
        };
        let got = run(&pos, &half, &[], &s, 1.0);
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
            let mut w = [want[i][0] + clr[i][0], want[i][1] + clr[i][1]];
            let m = (w[0] * w[0] + w[1] * w[1]).sqrt();
            if m > MAX_ACC {
                w = [w[0] * MAX_ACC / m, w[1] * MAX_ACC / m];
            }
            for k in 0..2 {
                assert!(
                    (got[i][k] - w[k]).abs() < 1e-6 * (1.0 + w[k].abs()),
                    "member {i}: {} vs {}",
                    got[i][k],
                    w[k]
                );
            }
        }
    }

    #[test]
    fn a_kept_neighbour_list_gives_the_forces_of_a_fresh_one() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let n = 300;
        let mut pos: Vec<V2> = (0..n)
            .map(|_| [rnd() * 6_000.0 - 3_000.0, rnd() * 4_000.0 - 2_000.0])
            .collect();
        let half: Vec<V2> = (0..n)
            .map(|_| [60.0 + rnd() * 150.0, 30.0 + rnd() * 60.0])
            .collect();
        let s = GraphLayout {
            centre_pull: 0.0,
            ..GraphLayout::default()
        };
        let (mut near, mut scr, mut acc) =
            (Neighbours::default(), LayoutScratch::default(), Vec::new());
        layout_acc(
            &s,
            &vec![1.0; n],
            &pos,
            &half,
            &[],
            &mut acc,
            &mut scr,
            &mut near,
        );
        assert!(scr.built && near.builds == 1);
        let skin = near.skin;
        assert!(skin > 0.0);
        let mut kept = 0;
        for step in 0..40 {
            for p in &mut pos {
                p[0] += (rnd() - 0.5) * 0.06 * skin;
                p[1] += (rnd() - 0.5) * 0.06 * skin;
            }
            if step == 25 {
                pos[7][0] += 2.0 * skin;
            }
            layout_acc(
                &s,
                &vec![1.0; n],
                &pos,
                &half,
                &[],
                &mut acc,
                &mut scr,
                &mut near,
            );
            kept += usize::from(!scr.built);
            if step == 0 {
                assert!(!scr.built, "small moves keep the list");
            }
            if step == 25 {
                assert!(scr.built, "a move past the skin rebuilds it");
            }
            let fresh = run(&pos, &half, &[], &s, 1.0);
            for i in 0..n {
                for k in 0..2 {
                    assert!(
                        (acc[i][k] - fresh[i][k]).abs() <= 1e-9 * (1.0 + fresh[i][k].abs()),
                        "step {step}, member {i}: {} vs {}",
                        acc[i][k],
                        fresh[i][k]
                    );
                }
            }
        }
        assert!(
            kept >= 20,
            "the list was kept for most steps ({kept} of 40)"
        );
    }

    #[test]
    fn a_pair_beyond_the_list_counts_once_it_comes_within_reach() {
        let s = only_repulsion();
        let half = [[100.0, 40.0], [100.0, 40.0]];
        let (mut near, mut scr, mut acc) =
            (Neighbours::default(), LayoutScratch::default(), Vec::new());
        let mut pos = [[0.0, 0.0], [672.0 + 1.05 * 67.2, 0.0]];
        layout_acc(
            &s,
            &[1.0; 2],
            &pos,
            &half,
            &[],
            &mut acc,
            &mut scr,
            &mut near,
        );
        assert!((near.skin - 67.2).abs() < 1e-9);
        assert!(near.is_empty(), "beyond reach plus skin: not listed");
        pos[0][0] += 0.3 * 67.2;
        pos[1][0] -= 0.3 * 67.2;
        layout_acc(
            &s,
            &[1.0; 2],
            &pos,
            &half,
            &[],
            &mut acc,
            &mut scr,
            &mut near,
        );
        assert!(!scr.built && acc[1][0] == 0.0);
        pos[0][0] += 0.3 * 67.2;
        pos[1][0] -= 0.3 * 67.2;
        layout_acc(
            &s,
            &[1.0; 2],
            &pos,
            &half,
            &[],
            &mut acc,
            &mut scr,
            &mut near,
        );
        assert!(scr.built && scr.pairs == 1 && acc[1][0] > 0.0, "{:?}", acc);
    }

    #[test]
    fn new_members_or_sizes_rebuild_the_list() {
        let s = only_repulsion();
        let mut g = Graph::new(1, s);
        g.set_members(vec![1, 2]);
        let (mut scr, mut acc) = (LayoutScratch::default(), Vec::new());
        let pos = [[0.0, 0.0], [400.0, 0.0]];
        layout_acc(
            &g.settings,
            &[1.0; 2],
            &pos,
            &[[100.0, 40.0]; 2],
            &[],
            &mut acc,
            &mut scr,
            &mut g.near,
        );
        layout_acc(
            &g.settings,
            &[1.0; 2],
            &pos,
            &[[100.0, 40.0]; 2],
            &[],
            &mut acc,
            &mut scr,
            &mut g.near,
        );
        assert!(!scr.built);
        layout_acc(
            &g.settings,
            &[1.0; 2],
            &pos,
            &[[150.0, 40.0], [100.0, 40.0]],
            &[],
            &mut acc,
            &mut scr,
            &mut g.near,
        );
        assert!(scr.built, "a card opened");
        g.set_members(vec![1, 3]);
        layout_acc(
            &g.settings,
            &[1.0; 2],
            &pos,
            &[[150.0, 40.0], [100.0, 40.0]],
            &[],
            &mut acc,
            &mut scr,
            &mut g.near,
        );
        assert!(scr.built, "another member");
    }

    #[test]
    fn cell_keys_sort_by_column_then_row() {
        let cells = [
            (-2i64, 5i64),
            (-2, -1),
            (-1, -3),
            (0, -1),
            (0, 0),
            (0, 1),
            (3, -7),
            (-5, 2_000_000),
        ];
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
        let s = GraphLayout {
            centre_pull: 100.0,
            ..GraphLayout::default()
        };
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
