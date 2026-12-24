use crate::host::Host;
use crate::input::camera::Spring;
use crate::shell::placements::{ContentRef, Row, pl_flags};
use crate::stage::Stage;
use crate::stage::input::Grab;
use crate::time::{Ns, now_ns};

pub const SLIDE_OMEGA: f64 = 12.0;
pub const SETTLED: f64 = 0.25;
pub const MIN_TRAVEL: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RowSlide {
    pub row: Row,
    content: ContentRef,
    x: Spring,
    y: Spring,
    written_at: Ns,
}

impl RowSlide {
    pub fn to(&self) -> [f64; 2] {
        [self.x.to, self.y.to]
    }
}

#[derive(Debug, Default)]
pub(crate) struct RowSlides {
    pub list: Vec<RowSlide>,
    pub next: Option<Ns>,
    pub riding: bool,
    pub counts: [u64; 2],
}

fn springs(from: [f64; 2], to: [f64; 2], t: Ns) -> (Spring, Spring) {
    (
        Spring {
            x0: from[0],
            v0: 0.0,
            to: to[0],
            omega: SLIDE_OMEGA,
            t0: t,
        },
        Spring {
            x0: from[1],
            v0: 0.0,
            to: to[1],
            omega: SLIDE_OMEGA,
            t0: t,
        },
    )
}

fn shifted(s: &Spring, d: f64) -> Spring {
    Spring {
        x0: s.x0 + d,
        to: s.to + d,
        ..*s
    }
}

impl<H: Host> Stage<H> {
    fn put_row(&mut self, row: Row, x: f64, y: f64) {
        match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => self.move_item(item, x, y),
            _ => self.move_row(row, x, y),
        }
    }

    pub(crate) fn row_slide_period(&self, row: Row) -> Option<Ns> {
        let i = row as usize;
        let pl = &self.shell.placements;
        if i >= pl.flags.len() || pl.flags[i] & (pl_flags::HIDDEN | pl_flags::REMOVED) != 0 {
            return None;
        }
        let ws = self.shell.workspaces.get(pl.workspace[i] as usize)?;
        ws.shown_by
            .iter()
            .map(|&v| self.shell.views[v as usize].output as usize)
            .filter(|&o| self.presentable(o))
            .map(|o| self.outputs[o].clock.period_ns.max(1_000_000))
            .min()
    }

    pub(crate) fn slide_row_to(&mut self, row: Row, to: [f64; 2]) {
        if row >= self.shell.placements.len() || !to[0].is_finite() || !to[1].is_finite() {
            return;
        }
        let now = now_ns();
        if let Some(s) = self.shell.slides.list.iter_mut().find(|s| s.row == row) {
            if s.to() != to {
                s.x = s.x.retarget(now, to[0]);
                s.y = s.y.retarget(now, to[1]);
                self.shell.slides.next = Some(now);
            }
            return;
        }
        let at = self.shell.placements.resolved[row as usize].pos;
        let d = [to[0] - at[0], to[1] - at[1]];
        if d[0] * d[0] + d[1] * d[1] < MIN_TRAVEL * MIN_TRAVEL
            || self.row_slide_period(row).is_none()
        {
            self.put_row(row, to[0], to[1]);
            return;
        }
        let (x, y) = springs([at[0], at[1]], to, now);
        let content = self.shell.placements.content[row as usize];
        self.shell.slides.list.push(RowSlide {
            row,
            content,
            x,
            y,
            written_at: 0,
        });
        self.shell.slides.next = Some(now);
    }

    pub(crate) fn ride_row_to(&mut self, row: Row, to: [f64; 2]) {
        if row >= self.shell.placements.len() || !to[0].is_finite() || !to[1].is_finite() {
            return;
        }
        let Some(k) = self.shell.slides.list.iter().position(|s| s.row == row) else {
            self.put_row(row, to[0], to[1]);
            return;
        };
        let now = now_ns();
        let s = &mut self.shell.slides.list[k];
        let d = [to[0] - s.x.to, to[1] - s.y.to];
        s.x = shifted(&s.x, d[0]);
        s.y = shifted(&s.y, d[1]);
        s.written_at = now;
        let (x, y) = (s.x.at(now).0, s.y.at(now).0);
        self.put_row(row, x, y);
    }

    pub(crate) fn stop_row_slide(&mut self, row: Row) {
        if !self.shell.slides.list.is_empty() {
            self.shell.slides.list.retain(|s| s.row != row);
        }
    }

    pub fn row_sliding(&self, row: Row) -> bool {
        self.shell.slides.list.iter().any(|s| s.row == row)
    }

    pub fn row_slides_due(&mut self) -> bool {
        if self.shell.slides.list.is_empty() {
            self.shell.slides.next = None;
            return false;
        }
        let now = now_ns();
        let held = match self.seat.grab {
            Grab::Move { row, .. } | Grab::Resize { row, .. } => Some(row),
            _ => None,
        };
        let mut wrote = false;
        let mut next: Option<Ns> = None;
        let mut k = 0;
        while k < self.shell.slides.list.len() {
            let s = self.shell.slides.list[k];
            let i = s.row as usize;
            let pl = &self.shell.placements;
            let left = i >= pl.flags.len()
                || pl.flags[i] & pl_flags::REMOVED != 0
                || pl.content[i] != s.content
                || held == Some(s.row)
                || self.seat.moving.iter().any(|m| m.0 == s.row);
            if left {
                self.shell.slides.list.swap_remove(k);
                self.shell.slides.counts[1] += 1;
                continue;
            }
            let to = s.to();
            let period = self.row_slide_period(s.row);
            let arrived = s.x.settled(now, SETTLED) && s.y.settled(now, SETTLED);
            let (Some(period), false) = (period, arrived) else {
                self.shell.slides.list.swap_remove(k);
                self.shell.slides.counts[1] += 1;
                let at = self.shell.placements.resolved[i].pos;
                if at[0] != to[0] || at[1] != to[1] {
                    self.put_row(s.row, to[0], to[1]);
                    wrote = true;
                }
                continue;
            };
            let mut due = s.written_at.saturating_add(period);
            if s.written_at == 0 || due <= now {
                let (x, y) = (s.x.at(now).0, s.y.at(now).0);
                self.put_row(s.row, x, y);
                self.shell.slides.list[k].written_at = now;
                self.shell.slides.counts[0] += 1;
                wrote = true;
                due = now.saturating_add(period);
            }
            next = Some(next.map_or(due, |n| n.min(due)));
            k += 1;
        }
        self.shell.slides.next = next;
        wrote
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_starts_where_the_row_is_and_ends_at_its_place() {
        let (x, y) = springs([10.0, -4.0], [310.0, 96.0], 1_000);
        assert_eq!((x.at(1_000).0, y.at(1_000).0), (10.0, -4.0));
        let t = 1_000 + 900_000_000;
        assert!(
            x.settled(t, SETTLED) && y.settled(t, SETTLED),
            "{:?} {:?}",
            x.at(t),
            y.at(t)
        );
        assert!(!x.settled(1_000 + 100_000_000, SETTLED));
    }

    #[test]
    fn a_carried_slide_is_the_same_motion_further_along() {
        let (x, _) = springs([0.0, 0.0], [100.0, 0.0], 0);
        let moved = shifted(&x, 40.0);
        for t in [0, 50_000_000, 200_000_000, 900_000_000] {
            let (a, va) = x.at(t);
            let (b, vb) = moved.at(t);
            assert!(
                (b - a - 40.0).abs() < 1e-9 && (vb - va).abs() < 1e-9,
                "at {t}: {a} {b}"
            );
        }
        assert_eq!(moved.to, 140.0);
    }
}
