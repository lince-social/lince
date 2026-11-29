//! Nodes the Stage turns at a constant rate (`PropPatch::Spin`; DECISIONS.md DS-94; design: `05ab`,
//! the Time Castle's dial as "its own node … rotated by a periodic animation on the Stage").
//!
//! Content describes a turn once — the node's transform at an epoch, a pivot, a rate — and the
//! Stage writes the node's transform only when the turn would show: when a point at the given
//! radius would have moved half a device pixel since the last write, on a view that shows the item
//! at Live, and no more often than that view's output refreshes. A dial of 240 px that turns once
//! an hour is one table entry written about every 1.2 s at zoom 1; nothing is encoded again.
//!
//! - **The angle is `rate × (now − epoch)`, computed each time** from the clock both threads read:
//!   it cannot drift, whatever was skipped.
//! - **Nothing at rest.** The next write is one more deadline of the input tick's
//!   (`Stage::input_deadline`): no timer of its own. Between two writes nothing runs for a spin
//!   except, in a turn that happens anyway, one look at whether and how large its item shows
//!   (`spins_due`: a few dozen ns).
//! - **Nothing while no view shows the item at Live** — hidden, in a workspace no view shows,
//!   outside every view's margin, below Live, wholly behind something opaque: no write and no
//!   deadline. The look that first finds it shown again writes it, and that look runs at the end
//!   of `on_mail`, which every frame begins with: the frame that shows it draws the angle of now.
//! - Hit regions in the node turn with it (a hit maps the point through the node), and so do the
//!   cards that rest beside points of it (DS-93).
//! - **Upright** (`upright: true`): only the node's origin goes round the pivot; its axes stay as
//!   they are, so what it holds is never drawn turned — a dial's labels, each a node beside the
//!   dial with the dial's rate, epoch and radius, written in the dial's turn and always exactly
//!   upright (their text keeps the exact rasters).

use crate::geom::Rect;
use crate::host::Host;
use crate::shell::placements::{Row, pl_flags};
use crate::shell::view::{Lod, classify, thresholds};
use crate::stage::Stage;
use crate::time::{NS_PER_SEC, Ns, now_ns};
use lince_wire::ItemId;

/// How far (device px) a point at the radius may be from where the turn puts it before the node
/// is written again.
pub const STEP_PX: f64 = 0.5;

/// The angle of a turn at `now`, radians: from the rate and the time, never accumulated.
pub fn angle_at(rate: f64, epoch: Ns, now: Ns) -> f64 {
    let dt = if now >= epoch { (now - epoch) as f64 } else { -((epoch - now) as f64) };
    rate * (dt / NS_PER_SEC as f64)
}

/// `xf` turned by `angle` radians about `pivot` (in the space `xf` maps into): positive turns x
/// towards y — clockwise where y grows downwards. `upright`: only the origin goes round the pivot
/// and the axes stay `xf`'s to the bit, so nothing the node holds is drawn turned.
pub fn turned(xf: &[f32; 6], pivot: [f32; 2], angle: f64, upright: bool) -> [f32; 6] {
    let (s, c) = angle.rem_euclid(std::f64::consts::TAU).sin_cos();
    let (px, py) = (f64::from(pivot[0]), f64::from(pivot[1]));
    let m = xf.map(f64::from);
    // p ↦ pivot + R (p − pivot), after `xf`.
    let (tx, ty) = (m[4] - px, m[5] - py);
    let origin = [(c * tx - s * ty + px) as f32, (s * tx + c * ty + py) as f32];
    if upright {
        return [xf[0], xf[1], xf[2], xf[3], origin[0], origin[1]];
    }
    [(c * m[0] - s * m[1]) as f32, (s * m[0] + c * m[1]) as f32, (c * m[2] - s * m[3]) as f32, (s * m[2] + c * m[3]) as f32, origin[0], origin[1]]
}

/// How long a turn of `rate` rad/s takes to cover `angle` radians, in ns (rounded up; a rate too
/// small to count gives the far future).
fn time_for(angle: f64, rate: f64) -> Ns {
    (angle / rate.abs() * NS_PER_SEC as f64).ceil() as Ns
}

/// One node the Stage turns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spin {
    pub item: ItemId,
    pub slot: u32,
    /// The node's local transform at `epoch`.
    pub xf: [f32; 6],
    /// In the parent node's space.
    pub pivot: [f32; 2],
    /// Radians per second; never 0 here.
    pub rate: f64,
    pub epoch: Ns,
    /// In the parent node's space, px.
    pub radius: f32,
    /// Only the origin goes round the pivot: the axes stay `xf`'s.
    pub upright: bool,
    /// The angle last written, and when.
    written: f64,
    written_at: Ns,
    /// The views that list the item as wholly behind something opaque (a bit per view of its
    /// workspace, in `shown_by` order), as of the classifications counted in `seen`.
    behind: u32,
    seen: u64,
}

/// The nodes the Stage turns.
#[derive(Debug, Default)]
pub(crate) struct Spins {
    pub list: Vec<Spin>,
    /// When the next write of a spin whose item shows is due.
    pub next: Option<Ns>,
    /// Nodes written by a look (not the write a `Spin` patch itself makes), and spins looked at.
    pub counts: [u64; 2],
}

impl Spins {
    /// Content set or removed node `slot`: the Stage turns it no more.
    pub fn forget(&mut self, slot: u32) {
        if !self.list.is_empty() {
            self.list.retain(|s| s.slot != slot);
        }
    }
}

impl<H: Host> Stage<H> {
    /// `PropPatch::Spin`: node `slot` of `item` is written at its angle now and turned from here
    /// on (`upright`: its origin only). A rate of 0, or one that is no number, leaves it at `xf`.
    #[allow(clippy::too_many_arguments, reason = "a turn is these numbers")]
    pub(crate) fn set_spin(&mut self, item: ItemId, slot: u32, xf: [f32; 6], pivot: [f32; 2], rate: f64, epoch: Ns, radius: f32, upright: bool) {
        self.shell.spins.forget(slot);
        let rate = if rate.is_finite() { rate } else { 0.0 };
        let now = now_ns();
        let angle = angle_at(rate, epoch, now);
        let radius = if radius.is_finite() { radius.max(0.0) } else { 0.0 };
        let spin = Spin { item, slot, xf, pivot, rate, epoch, radius, upright, written: angle, written_at: now, behind: 0, seen: u64::MAX };
        self.write_spin(&spin, angle);
        if rate != 0.0 {
            // The look at the end of this `on_mail` works out when its next write is due.
            self.shell.spins.list.push(spin);
        }
    }

    /// Writes a spin's node at `angle`, damages its item's box and the disc it turns in, and lets
    /// the cards beside its points follow.
    fn write_spin(&mut self, spin: &Spin, angle: f64) {
        let local = turned(&spin.xf, spin.pivot, angle, spin.upright);
        {
            let Stage { nodes, tables, .. } = self;
            nodes.set_local(spin.slot, local, &mut |s, v| tables.inners.write(s, v));
        }
        if let Some(row) = self.item_row(spin.item) {
            let h = self.shell.placements.half_ext[row as usize];
            let (centre, k) = self.spin_parent(spin);
            let r = spin.radius * k as f32;
            let bounds = Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]).union(&Rect::from_xywh(centre[0] - r, centre[1] - r, 2.0 * r, 2.0 * r));
            self.damage_row(row, &bounds);
        }
        self.anchors_follow(spin.item);
    }

    /// A spin's pivot in its item's space, and how many item px one px of its parent node's space
    /// is (a node may sit in a scaled one).
    fn spin_parent(&self, spin: &Spin) -> ([f32; 2], f64) {
        match self.nodes.parent_of(spin.slot).filter(|&p| p != 0).and_then(|p| self.nodes.composed(p)) {
            Some(xf) => (crate::scene::nodes::apply(&xf, spin.pivot), f64::from((xf[0] * xf[3] - xf[2] * xf[1]).abs()).sqrt()),
            None => (spin.pivot, 1.0),
        }
    }

    /// Brings the spins whose item shows up to date: a node whose rim would have moved `STEP_PX`
    /// since its last write, and whose output has refreshed since, is written at its angle now;
    /// the first write due after this becomes the tick's deadline. Returns whether a node was
    /// written (damage to arm). Called at the end of `on_mail`: in every turn, and before every
    /// frame classifies its views. One branch while nothing turns. (Public for the measurement
    /// in `tests/spin_null.rs`; nothing else calls it.)
    pub fn spins_due(&mut self) -> bool {
        if self.shell.spins.list.is_empty() {
            return false;
        }
        let now = now_ns();
        let mut wrote = false;
        let mut next: Option<Ns> = None;
        let mut k = 0;
        while k < self.shell.spins.list.len() {
            let spin = self.shell.spins.list[k];
            // Its node went with its item, or is another item's now.
            if self.nodes.item_of(spin.slot) != Some(spin.item) {
                self.shell.spins.list.swap_remove(k);
                continue;
            }
            self.shell.spins.counts[1] += 1;
            if let Some((scale, period)) = self.spin_shown(k) {
                // The angle that moves the rim by the step on the largest view.
                let step = STEP_PX / (f64::from(spin.radius).max(1e-3) * scale.max(1e-9));
                let angle = angle_at(spin.rate, spin.epoch, now);
                let lag = (angle - spin.written).abs();
                // A remainder under a microsecond is the arithmetic's rounding: it counts as now,
                // so a write is not put off by a nanosecond and its cadence stays on its grid.
                let wait = if lag >= step { 0 } else { time_for(step - lag, spin.rate) };
                let reach = if wait < 1_000 { now } else { now.saturating_add(wait) };
                let mut due = reach.max(spin.written_at.saturating_add(period));
                if due <= now {
                    self.write_spin(&spin, angle);
                    let s = &mut self.shell.spins.list[k];
                    s.written = angle;
                    s.written_at = now;
                    self.shell.spins.counts[0] += 1;
                    wrote = true;
                    due = now.saturating_add(time_for(step, spin.rate).max(period));
                }
                next = Some(next.map_or(due, |n| n.min(due)));
            }
            k += 1;
        }
        self.shell.spins.next = next;
        wrote
    }

    /// Whether a view shows spin `k`'s item at Live; then the largest device scale of its node's
    /// parent space among those views (device px per px), and the shortest refresh period of
    /// their outputs.
    fn spin_shown(&mut self, k: usize) -> Option<(f64, Ns)> {
        let spin = self.shell.spins.list[k];
        let row: Row = self.item_row(spin.item)?;
        let i = row as usize;
        let pl = &self.shell.placements;
        if pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0 {
            return None;
        }
        let ws = self.shell.workspaces.get(pl.workspace[i] as usize)?;
        // Whether it is wholly behind something opaque is known from each flat view's last
        // classification: looked up again only when one of them has classified since.
        let seen = ws.shown_by.iter().fold(0u64, |a, &v| a.wrapping_mul(31).wrapping_add(u64::from(self.shell.views[v as usize].updates) + 1));
        let mut behind = spin.behind;
        if seen != spin.seen {
            behind = 0;
            for (n, &v) in ws.shown_by.iter().enumerate().take(32) {
                if self.shell.views[v as usize].visible.iter().any(|r| r.row == row && r.occluded) {
                    behind |= 1 << n;
                }
            }
        }
        let own = pl.resolved[i].scale;
        let mut best: Option<(f64, Ns)> = None;
        for (n, &v) in ws.shown_by.iter().enumerate() {
            let view = &self.shell.views[v as usize];
            let o = view.output as usize;
            if !self.presentable(o) {
                continue;
            }
            let scale = if self.is_spatial(v) {
                // A view in 3D lists the faces it draws, each about at its own size.
                if !view.visible.iter().any(|r| r.row == row && r.lod == Lod::Live && !r.occluded) {
                    continue;
                }
                f64::from(view.px_per_logical) * f64::from(own)
            } else {
                // The rule of a classification, with the camera of now: inside the view's margin
                // and at Live.
                let fat = view.world_rect().inflate_frac(thresholds::FAT);
                if pl.bx1[i] < fat.x0 || pl.bx0[i] > fat.x1 || pl.by1[i] < fat.y0 || pl.by0[i] > fat.y1 {
                    continue;
                }
                let ppu = view.px_per_unit();
                let (h, per) = (pl.half_ext[i], own * ppu as f32 / view.px_per_logical);
                let (k, _) = view.hysteresis_at(view.camera.zoom);
                let level = classify(Lod::Hidden, 2.0 * h[0] * per * k, 2.0 * h[1] * per * k, view.camera.zoom as f32 * own * k, false, pl.flags[i] & pl_flags::MUST_BE_LIVE != 0, view.live_bias);
                if level != Lod::Live {
                    continue;
                }
                // Behind something opaque, by a classification that still holds.
                if n < 32 && behind & (1 << n) != 0 && !view.needs_update() {
                    continue;
                }
                ppu * f64::from(own)
            };
            let period = self.outputs[o].clock.period_ns.max(1_000_000);
            best = Some(best.map_or((scale, period), |(s, p)| (s.max(scale), p.min(period))));
        }
        let best = best.map(|(s, p)| (s * self.spin_parent(&spin).1, p));
        let s = &mut self.shell.spins.list[k];
        (s.behind, s.seen) = (behind, seen);
        best
    }

    /// Nodes written by a look and spins looked at, since the start (tests, measurements).
    pub fn spin_counts(&self) -> [u64; 2] {
        self.shell.spins.counts
    }

    /// The nodes the Stage turns now.
    pub fn spinning(&self) -> usize {
        self.shell.spins.list.len()
    }

    /// Inner node `slot`'s transform into its item's space, as composed now (tests).
    pub fn node_transform(&self, slot: u32) -> Option<[f32; 6]> {
        self.nodes.composed(slot)
    }

    /// The angle last written for the node the Stage turns at `slot`, and when (tests).
    pub fn spin_written(&self, slot: u32) -> Option<(f64, Ns)> {
        self.shell.spins.list.iter().find(|s| s.slot == slot).map(|s| (s.written, s.written_at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 6], b: [f32; 6]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn the_angle_comes_from_the_rate_and_the_time_alone() {
        assert_eq!(angle_at(2.0, 1_000_000_000, 3_500_000_000), 5.0);
        // Before the epoch it is negative; a rate of 0 never turns.
        assert_eq!(angle_at(2.0, 3_000_000_000, 1_000_000_000), -4.0);
        assert_eq!(angle_at(0.0, 0, u64::MAX), 0.0);
        // A day of a dial that turns once an hour: 24 turns, to a nanoradian.
        let rate = std::f64::consts::TAU / 3600.0;
        assert!((angle_at(rate, 0, 86_400 * NS_PER_SEC) - 24.0 * std::f64::consts::TAU).abs() < 1e-9);
    }

    #[test]
    fn a_turn_is_about_the_pivot_after_the_nodes_own_transform() {
        let xf = [1.0, 0.0, 0.0, 1.0, 10.0, 20.0];
        // No angle: the transform itself. A whole turn: the same again.
        assert!(near(turned(&xf, [110.0, 120.0], 0.0, false), xf));
        assert!(near(turned(&xf, [110.0, 120.0], std::f64::consts::TAU, false), xf));
        // A quarter turn about (110, 120): the node's origin (10, 20) goes to (210, 20) — x towards
        // y — and its x axis points down.
        let q = turned(&xf, [110.0, 120.0], std::f64::consts::FRAC_PI_2, false);
        assert!(near(q, [0.0, 1.0, -1.0, 0.0, 210.0, 20.0]), "{q:?}");
        // The pivot itself never moves: the node's point (100, 100) lies on it.
        let p = crate::scene::nodes::apply(&turned(&xf, [110.0, 120.0], 1.234, false), [100.0, 100.0]);
        assert!((p[0] - 110.0).abs() < 1e-3 && (p[1] - 120.0).abs() < 1e-3, "{p:?}");
        // A scaled node keeps its scale.
        let s = turned(&[2.0, 0.0, 0.0, 2.0, 0.0, 0.0], [0.0, 0.0], std::f64::consts::PI, false);
        assert!(near(s, [-2.0, 0.0, 0.0, -2.0, 0.0, 0.0]), "{s:?}");
    }

    #[test]
    fn an_upright_turn_moves_the_origin_alone() {
        // A node at (210, 120), scaled by 2, 100 px right of the pivot (110, 120): a quarter turn
        // puts its origin 100 px below the pivot, and its axes are the very ones it had.
        let xf = [2.0, 0.0, 0.0, 2.0, 210.0, 120.0];
        let q = turned(&xf, [110.0, 120.0], std::f64::consts::FRAC_PI_2, true);
        assert_eq!(q[..4], xf[..4], "the axes to the bit");
        assert!((q[4] - 110.0).abs() < 1e-3 && (q[5] - 220.0).abs() < 1e-3, "{q:?}");
        // Its origin is where a turned node's would be.
        let t = turned(&xf, [110.0, 120.0], 0.777, false);
        let u = turned(&xf, [110.0, 120.0], 0.777, true);
        assert_eq!((u[4], u[5]), (t[4], t[5]));
        assert_eq!(u[..4], xf[..4]);
    }

    #[test]
    fn the_time_for_an_angle() {
        assert_eq!(time_for(1.0, 0.5), 2 * NS_PER_SEC);
        assert_eq!(time_for(1.0, -0.5), 2 * NS_PER_SEC);
        // A rate too small to count: never.
        assert_eq!(time_for(1.0, 1e-300), u64::MAX);
    }
}
