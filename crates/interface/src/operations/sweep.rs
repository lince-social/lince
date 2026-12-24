use super::plan::EventId;
use super::quantity::Q;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Opening,
    Receipt(EventId),
    Out,
    Pick(EventId),
    Stops,
    Starts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub t: Q,
    pub stock: Q,
    pub rate: Q,
    pub cause: Cause,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timeline {
    pub points: Vec<Point>,
    pub swept: usize,
}

impl Timeline {
    pub fn at(&self, t: Q) -> Option<Q> {
        let p = self.points.iter().rev().find(|p| p.t <= t)?;
        p.stock.plus(p.rate.times(t.minus(p.t)?)?)
    }

    pub fn first_out(&self, before: Q) -> Option<Q> {
        self.points
            .iter()
            .find(|p| p.cause == Cause::Out && p.t < before)
            .map(|p| p.t)
    }

    pub fn picked(&self, event: EventId) -> Option<Q> {
        self.points
            .iter()
            .find(|p| p.cause == Cause::Pick(event))
            .map(|p| p.t)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Resume<'a> {
    pub base: &'a Timeline,
    pub at: Q,
}

fn start(opening: Q, rate: Q, resume: Option<Resume<'_>>) -> (Vec<Point>, Q, Q, Option<Q>) {
    let mut points = Vec::new();
    if let Some(r) = resume {
        points.extend(r.base.points.iter().copied().take_while(|p| p.t < r.at));
    }
    match points.last() {
        Some(last) => {
            let (t, s) = (last.t, last.stock);
            (points, t, s, resume.map(|r| r.at))
        }
        None => {
            points.push(Point {
                t: Q::ZERO,
                stock: opening,
                rate,
                cause: Cause::Opening,
            });
            (points, Q::ZERO, opening, None)
        }
    }
}

fn falling(s: Q, draw: Q) -> Option<Q> {
    if s.is_positive() {
        Q::ZERO.minus(draw)
    } else {
        Some(Q::ZERO)
    }
}

pub fn drawn(
    opening: Q,
    draw: Q,
    receipts: &[(Q, Q, EventId)],
    resume: Option<Resume<'_>>,
) -> Option<Timeline> {
    let (mut points, mut t, mut s, from) = start(opening, falling(opening, draw)?, resume);
    let mut swept = 0usize;
    for &(te, qty, id) in receipts.iter().filter(|r| from.is_none_or(|at| r.0 >= at)) {
        if te > t && s.is_positive() && draw.is_positive() {
            let out = t.plus(s.over(draw)?)?;
            if out < te {
                points.push(Point {
                    t: out,
                    stock: Q::ZERO,
                    rate: Q::ZERO,
                    cause: Cause::Out,
                });
                s = Q::ZERO;
            } else {
                s = s.minus(draw.times(te.minus(t)?)?)?;
            }
        }
        if te > t {
            t = te;
        }
        s = s.plus(qty)?;
        points.push(Point {
            t,
            stock: s,
            rate: falling(s, draw)?,
            cause: Cause::Receipt(id),
        });
        swept = swept.checked_add(1)?;
    }
    if s.is_positive() && draw.is_positive() {
        points.push(Point {
            t: t.plus(s.over(draw)?)?,
            stock: Q::ZERO,
            rate: Q::ZERO,
            cause: Cause::Out,
        });
    }
    Some(Timeline { points, swept })
}

pub fn idle(input: &Timeline) -> Vec<(Q, Option<Q>)> {
    let mut out = Vec::new();
    let mut since = input
        .points
        .first()
        .filter(|p| !p.stock.is_positive())
        .map(|p| p.t);
    for p in &input.points {
        match p.cause {
            Cause::Out => {
                if since.is_none() {
                    since = Some(p.t);
                }
            }
            Cause::Receipt(_) if p.stock.is_positive() => {
                if let Some(a) = since.take() {
                    out.push((a, Some(p.t)));
                }
            }
            _ => {}
        }
    }
    if let Some(a) = since {
        out.push((a, None));
    }
    out
}

pub fn first_difference(a: &[(Q, Option<Q>)], b: &[(Q, Option<Q>)]) -> Option<Q> {
    for i in 0..a.len().max(b.len()) {
        match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) if x == y => continue,
            (Some(x), Some(y)) if x.0 != y.0 => return Some(x.0.min(y.0)),
            (Some(x), Some(y)) => {
                return match (x.1, y.1) {
                    (Some(p), Some(q)) => Some(p.min(q)),
                    (Some(p), None) | (None, Some(p)) => Some(p),
                    (None, None) => None,
                };
            }
            (Some(x), None) | (None, Some(x)) => return Some(x.0),
            (None, None) => return None,
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub event: EventId,
    pub ships: Q,
    pub quantity: Q,
}

fn running(idle: &[(Q, Option<Q>)], t: Q) -> bool {
    !idle.iter().any(|(a, b)| *a <= t && b.is_none_or(|b| t < b))
}

pub fn made(
    opening: Q,
    rate: Q,
    idle: &[(Q, Option<Q>)],
    picks: &[Pick],
    resume: Option<Resume<'_>>,
) -> Option<Timeline> {
    let slope = |t: Q| if running(idle, t) { rate } else { Q::ZERO };
    let (mut points, mut t, mut s, from) = start(opening, slope(Q::ZERO), resume);
    let kept: Vec<EventId> = points
        .iter()
        .filter_map(|p| match p.cause {
            Cause::Pick(e) => Some(e),
            _ => None,
        })
        .collect();
    let mut changes: Vec<(Q, bool)> = Vec::new();
    for &(a, b) in idle {
        changes.push((a, false));
        if let Some(b) = b {
            changes.push((b, true));
        }
    }
    changes.sort();
    let mut swept = 0usize;
    for pick in picks
        .iter()
        .filter(|p| from.is_none() || !kept.contains(&p.event))
    {
        swept = swept.checked_add(1)?;
        if pick.ships > t {
            let since = t;
            for &(c, starts) in changes.iter().filter(|c| c.0 > since && c.0 <= pick.ships) {
                s = s.plus(slope(t).times(c.minus(t)?)?)?;
                t = c;
                points.push(Point {
                    t,
                    stock: s,
                    rate: slope(t),
                    cause: if starts { Cause::Starts } else { Cause::Stops },
                });
            }
            s = s.plus(slope(t).times(pick.ships.minus(t)?)?)?;
            t = pick.ships;
        }
        let mut filled = s >= pick.quantity;
        while !filled {
            let next = changes.iter().find(|c| c.0 > t).copied();
            if running(idle, t) {
                let ready = t.plus(pick.quantity.minus(s)?.over(rate)?)?;
                if next.is_none_or(|(n, _)| ready <= n) {
                    s = pick.quantity;
                    t = ready;
                    filled = true;
                    continue;
                }
            }
            let Some((n, starts)) = next else { break };
            s = s.plus(slope(t).times(n.minus(t)?)?)?;
            t = n;
            points.push(Point {
                t,
                stock: s,
                rate: slope(t),
                cause: if starts { Cause::Starts } else { Cause::Stops },
            });
        }
        if filled {
            s = s.minus(pick.quantity)?;
            points.push(Point {
                t,
                stock: s,
                rate: slope(t),
                cause: Cause::Pick(pick.event),
            });
        }
    }
    Some(Timeline { points, swept })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(n: i128) -> Q {
        Q::int(n)
    }

    #[test]
    fn a_stock_out_is_found_in_closed_form_and_waits_for_the_next_receipt() {
        let t = drawn(q(30_000), q(10_000), &[(q(5), q(50_000), 0)], None).unwrap();
        assert_eq!(t.first_out(q(100)), Some(q(3)));
        assert_eq!(idle(&t), vec![(q(3), Some(q(5))), (q(10), None)]);
        assert_eq!(t.at(q(4)), Some(Q::ZERO));
        assert_eq!(t.at(q(6)), Some(q(40_000)));
        assert_eq!(t.swept, 1);
        let more = drawn(q(40_000), q(10_000), &[(q(5), q(50_000), 0)], None).unwrap();
        assert_eq!(more.first_out(q(100)), Some(q(4)));
    }

    #[test]
    fn a_resumed_sweep_keeps_what_came_before_and_matches_a_full_one() {
        let receipts = [
            (q(1), q(20_000), 0),
            (q(2), q(60_000), 1),
            (q(9), q(50_000), 2),
        ];
        let base = drawn(q(30_000), q(10_000), &receipts, None).unwrap();
        let moved = [
            (q(1), q(20_000), 0),
            (q(7), q(60_000), 1),
            (q(9), q(50_000), 2),
        ];
        let full = drawn(q(30_000), q(10_000), &moved, None).unwrap();
        let resumed = drawn(
            q(30_000),
            q(10_000),
            &moved,
            Some(Resume {
                base: &base,
                at: q(2),
            }),
        )
        .unwrap();
        assert_eq!(resumed.points, full.points);
        assert_eq!((full.swept, resumed.swept), (3, 2));
        assert_eq!(first_difference(&idle(&base), &idle(&full)), Some(q(5)));
        assert_eq!(first_difference(&idle(&base), &idle(&base)), None);
    }

    #[test]
    fn an_order_waits_for_the_line_to_make_enough() {
        let idle = [(q(5), Some(q(7)))];
        let picks = [
            Pick {
                event: 3,
                ships: q(2),
                quantity: q(10_000),
            },
            Pick {
                event: 4,
                ships: q(6),
                quantity: q(43_000),
            },
            Pick {
                event: 5,
                ships: q(9),
                quantity: q(16_000),
            },
        ];
        let t = made(q(5_000), q(8_000), &idle, &picks, None).unwrap();
        assert_eq!(t.picked(3), Some(q(2)));
        assert_eq!(t.picked(4), Some(q(8)));
        assert_eq!(t.picked(5), Some(q(10)));
        assert_eq!(t.at(q(6)), Some(q(35_000)));
        let stopped = made(q(5_000), q(8_000), &[(q(1), None)], &picks[1..2], None).unwrap();
        assert_eq!(stopped.picked(4), None);
        assert_eq!(stopped.at(q(6)), Some(q(13_000)));
    }
}
