use std::sync::atomic::Ordering;

use crate::geom::Rect;
use crate::host::Host;
use crate::shell::placements::{Row, pl_flags};
use crate::shell::view::{Lod, classify, thresholds};
use crate::stage::Stage;
use crate::time::{NS_PER_SEC, Ns, now_ns};
use lince_wire::ItemId;

pub const STEP_PX: f64 = 0.5;

pub fn angle_at(rate: f64, epoch: Ns, now: Ns) -> f64 {
    let dt = if now >= epoch {
        (now - epoch) as f64
    } else {
        -((epoch - now) as f64)
    };
    rate * (dt / NS_PER_SEC as f64)
}

pub fn turned(xf: &[f32; 6], pivot: [f32; 2], angle: f64, upright: bool) -> [f32; 6] {
    let (s, c) = angle.rem_euclid(std::f64::consts::TAU).sin_cos();
    let (px, py) = (f64::from(pivot[0]), f64::from(pivot[1]));
    let m = xf.map(f64::from);
    let (tx, ty) = (m[4] - px, m[5] - py);
    let origin = [(c * tx - s * ty + px) as f32, (s * tx + c * ty + py) as f32];
    if upright {
        return [xf[0], xf[1], xf[2], xf[3], origin[0], origin[1]];
    }
    [
        (c * m[0] - s * m[1]) as f32,
        (s * m[0] + c * m[1]) as f32,
        (c * m[2] - s * m[3]) as f32,
        (s * m[2] + c * m[3]) as f32,
        origin[0],
        origin[1],
    ]
}

fn time_for(angle: f64, rate: f64) -> Ns {
    (angle / rate.abs() * NS_PER_SEC as f64).ceil() as Ns
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spin {
    pub item: ItemId,
    pub slot: u32,
    pub xf: [f32; 6],
    pub pivot: [f32; 2],
    pub rate: f64,
    pub epoch: Ns,
    pub radius: f32,
    step_px: f64,
    pub upright: bool,
    written: f64,
    written_at: Ns,
    behind: u32,
    seen: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Spins {
    pub list: Vec<Spin>,
    pub next: Option<Ns>,
    pub counts: [u64; 2],
}

impl Spins {
    pub fn forget(&mut self, slot: u32) {
        if !self.list.is_empty() {
            self.list.retain(|s| s.slot != slot);
        }
    }
}

impl<H: Host> Stage<H> {
    #[allow(clippy::too_many_arguments, reason = "a turn is these numbers")]
    pub(crate) fn set_spin(
        &mut self,
        item: ItemId,
        slot: u32,
        xf: [f32; 6],
        pivot: [f32; 2],
        rate: f64,
        epoch: Ns,
        radius: f32,
        step_px: f32,
        upright: bool,
    ) {
        self.shell.spins.forget(slot);
        let rate = if rate.is_finite() { rate } else { 0.0 };
        let now = now_ns();
        let angle = angle_at(rate, epoch, now);
        let radius = if radius.is_finite() {
            radius.max(0.0)
        } else {
            0.0
        };
        let spin = Spin {
            item,
            slot,
            xf,
            pivot,
            rate,
            epoch,
            radius,
            step_px: if step_px.is_finite() {
                f64::from(step_px.max(0.0))
            } else {
                STEP_PX
            },
            upright,
            written: angle,
            written_at: now,
            behind: 0,
            seen: u64::MAX,
        };
        self.write_spin(&spin, angle);
        if rate != 0.0 {
            self.shell.spins.list.push(spin);
        }
    }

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
            let bounds = Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]).union(&Rect::from_xywh(
                centre[0] - r,
                centre[1] - r,
                2.0 * r,
                2.0 * r,
            ));
            self.damage_row(row, &bounds);
        }
        self.anchors_spin(spin.item, spin.slot);
    }

    fn spin_parent(&self, spin: &Spin) -> ([f32; 2], f64) {
        match self
            .nodes
            .parent_of(spin.slot)
            .filter(|&p| p != 0)
            .and_then(|p| self.nodes.composed(p))
        {
            Some(xf) => (
                crate::scene::nodes::apply(&xf, spin.pivot),
                f64::from((xf[0] * xf[3] - xf[2] * xf[1]).abs()).sqrt(),
            ),
            None => (spin.pivot, 1.0),
        }
    }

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
            if self.nodes.item_of(spin.slot) != Some(spin.item) {
                self.shell.spins.list.swap_remove(k);
                continue;
            }
            self.shell.spins.counts[1] += 1;
            if let Some((scale, period)) = self.spin_shown(k) {
                let step = spin.step_px / (f64::from(spin.radius).max(1e-3) * scale.max(1e-9));
                let angle = angle_at(spin.rate, spin.epoch, now);
                let lag = (angle - spin.written).abs();
                let wait = if lag >= step {
                    0
                } else {
                    time_for(step - lag, spin.rate)
                };
                let reach = if wait < 1_000 {
                    now
                } else {
                    now.saturating_add(wait)
                };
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
        if wrote {
            self.status.spin_writes.fetch_add(1, Ordering::Relaxed);
        }
        wrote
    }

    fn spin_shown(&mut self, k: usize) -> Option<(f64, Ns)> {
        let spin = self.shell.spins.list[k];
        let row: Row = self.item_row(spin.item)?;
        let i = row as usize;
        let pl = &self.shell.placements;
        if pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0 {
            return None;
        }
        let ws = self.shell.workspaces.get(pl.workspace[i] as usize)?;
        let seen = ws.shown_by.iter().fold(0u64, |a, &v| {
            a.wrapping_mul(31)
                .wrapping_add(u64::from(self.shell.views[v as usize].updates) + 1)
        });
        let mut behind = spin.behind;
        if seen != spin.seen {
            behind = 0;
            for (n, &v) in ws.shown_by.iter().enumerate().take(32) {
                if self.shell.views[v as usize]
                    .visible
                    .iter()
                    .any(|r| r.row == row && r.occluded)
                {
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
                if !view
                    .visible
                    .iter()
                    .any(|r| r.row == row && r.lod == Lod::Live && !r.occluded)
                {
                    continue;
                }
                f64::from(view.px_per_logical) * f64::from(own)
            } else {
                let fat = view.world_rect().inflate_frac(thresholds::FAT);
                if pl.bx1[i] < fat.x0
                    || pl.bx0[i] > fat.x1
                    || pl.by1[i] < fat.y0
                    || pl.by0[i] > fat.y1
                {
                    continue;
                }
                let ppu = view.px_per_unit();
                let (h, per) = (pl.half_ext[i], own * ppu as f32 / view.px_per_logical);
                let (k, _) = view.hysteresis_at(view.camera.zoom);
                let level = classify(
                    Lod::Hidden,
                    2.0 * h[0] * per * k,
                    2.0 * h[1] * per * k,
                    view.camera.zoom as f32 * own * k,
                    false,
                    pl.flags[i] & pl_flags::MUST_BE_LIVE != 0,
                    view.live_bias,
                );
                if level != Lod::Live {
                    continue;
                }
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

    pub fn spin_counts(&self) -> [u64; 2] {
        self.shell.spins.counts
    }

    pub fn spinning(&self) -> usize {
        self.shell.spins.list.len()
    }

    pub fn node_transform(&self, slot: u32) -> Option<[f32; 6]> {
        self.nodes.composed(slot)
    }

    pub fn spin_written(&self, slot: u32) -> Option<(f64, Ns)> {
        self.shell
            .spins
            .list
            .iter()
            .find(|s| s.slot == slot)
            .map(|s| (s.written, s.written_at))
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
        assert_eq!(angle_at(2.0, 3_000_000_000, 1_000_000_000), -4.0);
        assert_eq!(angle_at(0.0, 0, u64::MAX), 0.0);
        let rate = std::f64::consts::TAU / 3600.0;
        assert!(
            (angle_at(rate, 0, 86_400 * NS_PER_SEC) - 24.0 * std::f64::consts::TAU).abs() < 1e-9
        );
    }

    #[test]
    fn a_turn_is_about_the_pivot_after_the_nodes_own_transform() {
        let xf = [1.0, 0.0, 0.0, 1.0, 10.0, 20.0];
        assert!(near(turned(&xf, [110.0, 120.0], 0.0, false), xf));
        assert!(near(
            turned(&xf, [110.0, 120.0], std::f64::consts::TAU, false),
            xf
        ));
        let q = turned(&xf, [110.0, 120.0], std::f64::consts::FRAC_PI_2, false);
        assert!(near(q, [0.0, 1.0, -1.0, 0.0, 210.0, 20.0]), "{q:?}");
        let p =
            crate::scene::nodes::apply(&turned(&xf, [110.0, 120.0], 1.234, false), [100.0, 100.0]);
        assert!(
            (p[0] - 110.0).abs() < 1e-3 && (p[1] - 120.0).abs() < 1e-3,
            "{p:?}"
        );
        let s = turned(
            &[2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
            [0.0, 0.0],
            std::f64::consts::PI,
            false,
        );
        assert!(near(s, [-2.0, 0.0, 0.0, -2.0, 0.0, 0.0]), "{s:?}");
    }

    #[test]
    fn an_upright_turn_moves_the_origin_alone() {
        let xf = [2.0, 0.0, 0.0, 2.0, 210.0, 120.0];
        let q = turned(&xf, [110.0, 120.0], std::f64::consts::FRAC_PI_2, true);
        assert_eq!(q[..4], xf[..4], "the axes to the bit");
        assert!(
            (q[4] - 110.0).abs() < 1e-3 && (q[5] - 220.0).abs() < 1e-3,
            "{q:?}"
        );
        let t = turned(&xf, [110.0, 120.0], 0.777, false);
        let u = turned(&xf, [110.0, 120.0], 0.777, true);
        assert_eq!((u[4], u[5]), (t[4], t[5]));
        assert_eq!(u[..4], xf[..4]);
    }

    #[test]
    fn the_time_for_an_angle() {
        assert_eq!(time_for(1.0, 0.5), 2 * NS_PER_SEC);
        assert_eq!(time_for(1.0, -0.5), 2 * NS_PER_SEC);
        assert_eq!(time_for(1.0, 1e-300), u64::MAX);
    }
}
