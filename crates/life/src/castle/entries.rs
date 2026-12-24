use crate::civil::{self, DAY, SECOND};
use lince_content::bus::{RecordId, RowKey};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Timed,
    AllDay,
    Overdue,
}

impl Category {
    pub fn parse(s: &str) -> Category {
        match s {
            "all-day" => Category::AllDay,
            "overdue" => Category::Overdue,
            _ => Category::Timed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Manual,
    Need,
    Recurring,
    Projection,
}

impl Origin {
    pub fn parse(s: &str) -> Origin {
        match s {
            "need" => Origin::Need,
            "recurring" => Origin::Recurring,
            "projection" => Origin::Projection,
            _ => Origin::Manual,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: RowKey,
    pub record: RecordId,
    pub title: Arc<str>,
    pub category: Category,
    pub origin: Origin,
    pub preview: bool,
    pub from_ms: i64,
    pub until_ms: Option<i64>,
    pub queue: Option<(i64, i64)>,
    pub quantity: Arc<str>,
    pub estimate_min: Option<i64>,
    pub dates: (Option<i32>, Option<i32>),
    pub intended_ms: Option<i64>,
    pub rule: Option<Arc<str>>,
    pub order: u32,
}

pub fn first_line(title: &str) -> Arc<str> {
    title
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map_or_else(|| Arc::from("Untitled event"), Arc::from)
}

impl Entry {
    pub fn time_at(&self, now: i64) -> (i64, Option<i64>) {
        match self.queue {
            Some((offset, duration)) => {
                let from = now.saturating_add(offset);
                (from, (duration > 0).then(|| from.saturating_add(duration)))
            }
            None => (self.from_ms, self.until_ms.filter(|&u| u > self.from_ms)),
        }
    }

    pub fn past_at(&self, now: i64) -> bool {
        self.queue.is_none()
            && self.category == Category::Timed
            && self.until_ms.unwrap_or(self.from_ms) < now
    }

    pub fn running_at(&self, now: i64) -> bool {
        let (from, until) = self.time_at(now);
        from <= now && until.is_some_and(|u| u > now)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub entry: usize,
    pub from_ms: i64,
    pub until_ms: Option<i64>,
    pub lane: u16,
    pub past: bool,
}

pub fn bands(entries: &[Entry], now: i64, until: i64, past_tasks: bool) -> Vec<Band> {
    let mut v: Vec<Band> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if e.category != Category::Timed {
            continue;
        }
        if e.past_at(now) {
            if past_tasks {
                v.push(Band {
                    entry: i,
                    from_ms: now,
                    until_ms: None,
                    lane: 0,
                    past: true,
                });
            }
            continue;
        }
        if e.queue.is_some() && !past_tasks {
            continue;
        }
        let (from, end) = e.time_at(now);
        let from = from.max(now);
        if from >= until && end.is_none_or(|_| from >= until) {
            continue;
        }
        let end = end.map(|u| u.min(until)).filter(|&u| u > from);
        v.push(Band {
            entry: i,
            from_ms: from,
            until_ms: end,
            lane: 0,
            past: false,
        });
    }
    v.sort_by(|a, b| {
        a.from_ms
            .cmp(&b.from_ms)
            .then(entries[a.entry].order.cmp(&entries[b.entry].order))
    });
    let mut ends: Vec<i64> = Vec::new();
    for b in v.iter_mut().filter(|b| b.until_ms.is_some()) {
        let lane = ends
            .iter()
            .position(|&e| e <= b.from_ms)
            .unwrap_or(ends.len());
        if lane == ends.len() {
            ends.push(0);
        }
        ends[lane] = b.until_ms.unwrap_or(b.from_ms);
        b.lane = lane.min(u16::MAX as usize) as u16;
    }
    let ranges: Vec<(i64, i64, u16)> = v
        .iter()
        .filter_map(|b| b.until_ms.map(|u| (b.from_ms, u, b.lane)))
        .collect();
    let mut taken: Vec<(i64, u16)> = Vec::new();
    for b in v.iter_mut().filter(|b| b.until_ms.is_none()) {
        let above = ranges
            .iter()
            .filter(|r| r.0 <= b.from_ms && b.from_ms < r.1)
            .map(|r| r.2 + 1)
            .max()
            .unwrap_or(0);
        let mut lane = above;
        while taken.iter().any(|&(t, l)| t == b.from_ms && l == lane) {
            lane += 1;
        }
        taken.push((b.from_ms, lane));
        b.lane = lane;
    }
    v
}

pub fn upcoming(entries: &[Entry], now: i64, until: i64, past_tasks: bool) -> Vec<(usize, i64)> {
    let mut current = Vec::new();
    let mut future = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if e.category != Category::Timed || (!past_tasks && e.queue.is_some()) || e.past_at(now) {
            continue;
        }
        let (from, end) = e.time_at(now);
        if from <= now && (end.is_some_and(|u| u > now) || (from == now && end.is_none())) {
            current.push((i, from, end.unwrap_or(now) - now));
        } else if from >= now && from < until {
            future.push((i, from, from - now));
        }
    }
    let by = |v: &mut Vec<(usize, i64, i64)>| {
        v.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then(entries[a.0].order.cmp(&entries[b.0].order))
        })
    };
    by(&mut current);
    by(&mut future);
    current
        .into_iter()
        .chain(future)
        .map(|(i, _, left)| (i, left))
        .collect()
}

fn clock_text(ms: i64, offset_ms: i64, aperture_ms: i64) -> String {
    if aperture_ms <= 60 * SECOND {
        civil::hh_mm_ss(ms, offset_ms)
    } else {
        civil::hh_mm(ms, offset_ms)
    }
}

fn month_day(ms: i64, offset_ms: i64) -> String {
    let (_, m, d) = civil::civil_from_days((ms + offset_ms).div_euclid(DAY));
    format!("{m:02}-{d:02}")
}

pub fn time_label(e: &Entry, now: i64, offset_ms: i64, aperture_ms: i64) -> String {
    if e.origin == Origin::Need {
        let q = e.quantity.trim_start_matches(['-', '\u{2212}']);
        return match e.estimate_min {
            Some(m) => format!("Needed: {q} · {m} min"),
            None => format!("Needed: {q}"),
        };
    }
    if e.category == Category::AllDay {
        let d = |x: Option<i32>| {
            x.map(|d| {
                let (y, m, dd) = civil::civil_from_days(i64::from(d));
                format!("{y:04}-{m:02}-{dd:02}")
            })
        };
        return match (d(e.dates.0), d(e.dates.1)) {
            (Some(a), Some(b)) if a != b => format!("{a} – {b}"),
            (Some(a), _) | (None, Some(a)) => a,
            (None, None) => String::new(),
        };
    }
    let (from, until) = e.time_at(now);
    let day = |ms: i64| (ms + offset_ms).div_euclid(DAY);
    let long = aperture_ms >= DAY;
    let one = |ms: i64, prefix: bool| {
        if long || prefix {
            format!(
                "{} {}",
                month_day(ms, offset_ms),
                clock_text(ms, offset_ms, aperture_ms)
            )
        } else {
            clock_text(ms, offset_ms, aperture_ms)
        }
    };
    let start = one(from, day(from) != day(now));
    match until {
        Some(u) => format!("{start} – {}", one(u, day(u) != day(from))),
        None => start,
    }
}

pub fn origin_text(e: &Entry, offset_ms: i64) -> String {
    match e.origin {
        Origin::Need => "Outstanding quantity on this Record".into(),
        Origin::Manual => "Scheduled on this Record".into(),
        Origin::Recurring => match e.intended_ms {
            Some(t) => format!(
                "Recurring occurrence scheduled for {} {}",
                month_day(t, offset_ms),
                civil::hh_mm_ss(t, offset_ms)
            ),
            None => "Recurring occurrence".into(),
        },
        Origin::Projection => "Projected by simulation".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::civil::{HOUR, MINUTE};

    const T0: i64 = 1_795_773_600_000;

    fn timed(key: u64, from: i64, until: Option<i64>) -> Entry {
        Entry {
            key,
            record: key,
            title: format!("E{key}").into(),
            category: Category::Timed,
            origin: Origin::Manual,
            preview: false,
            from_ms: from,
            until_ms: until,
            queue: None,
            quantity: "-1".into(),
            estimate_min: None,
            dates: (None, None),
            intended_ms: None,
            rule: None,
            order: key as u32,
        }
    }

    #[test]
    fn overlapping_ranges_take_the_lowest_free_lane_and_keep_it() {
        let e = vec![
            timed(1, T0, Some(T0 + 30 * MINUTE)),
            timed(2, T0 + 10 * MINUTE, Some(T0 + 50 * MINUTE)),
            timed(3, T0 + 35 * MINUTE, Some(T0 + 40 * MINUTE)),
            timed(4, T0 + 20 * MINUTE, None),
        ];
        let b = bands(&e, T0, T0 + HOUR, true);
        let lane = |k: usize| b.iter().find(|x| x.entry == k).map(|x| x.lane);
        assert_eq!(lane(0), Some(0));
        assert_eq!(lane(1), Some(1), "overlaps the first");
        assert_eq!(lane(2), Some(0), "the first lane is free again at 10:35");
        assert_eq!(
            lane(3),
            Some(2),
            "a point after the two ranges running at 10:20"
        );
    }

    #[test]
    fn bands_are_clipped_to_now_and_the_horizon_and_past_work_is_a_point_at_now() {
        let e = vec![
            timed(1, T0 - 20 * MINUTE, Some(T0 + 10 * MINUTE)),
            timed(2, T0 + 50 * MINUTE, Some(T0 + 2 * HOUR)),
            timed(3, T0 - 30 * MINUTE, Some(T0 - 5 * MINUTE)),
            timed(4, T0 + 2 * HOUR, None),
        ];
        let b = bands(&e, T0, T0 + HOUR, true);
        assert_eq!(
            b.len(),
            3,
            "the point beyond the horizon is not drawn: {b:?}"
        );
        let running = b.iter().find(|x| x.entry == 0).unwrap();
        assert_eq!(
            (running.from_ms, running.until_ms),
            (T0, Some(T0 + 10 * MINUTE))
        );
        let late = b.iter().find(|x| x.entry == 1).unwrap();
        assert_eq!(late.until_ms, Some(T0 + HOUR));
        let past = b.iter().find(|x| x.entry == 2).unwrap();
        assert!(past.past && past.from_ms == T0 && past.until_ms.is_none());
        assert_eq!(
            bands(&e, T0, T0 + HOUR, false).len(),
            2,
            "past tasks off hides past points"
        );
    }

    #[test]
    fn queued_work_moves_with_the_cursor() {
        let mut q = timed(1, 0, None);
        q.origin = Origin::Need;
        q.queue = Some((5 * MINUTE, 20 * MINUTE));
        assert_eq!(q.time_at(T0), (T0 + 5 * MINUTE, Some(T0 + 25 * MINUTE)));
        assert_eq!(
            q.time_at(T0 + HOUR),
            (T0 + HOUR + 5 * MINUTE, Some(T0 + HOUR + 25 * MINUTE))
        );
        assert_eq!(time_label(&q, T0, 0, HOUR), "Needed: 1");
        q.estimate_min = Some(30);
        assert_eq!(time_label(&q, T0, 0, HOUR), "Needed: 1 · 30 min");
    }

    #[test]
    fn the_upcoming_list_puts_running_work_first_with_the_time_left() {
        let e = vec![
            timed(1, T0 + 20 * MINUTE, Some(T0 + 30 * MINUTE)),
            timed(2, T0 - 10 * MINUTE, Some(T0 + 5 * MINUTE)),
            timed(3, T0 + 2 * HOUR, None),
        ];
        let u = upcoming(&e, T0, T0 + HOUR, true);
        assert_eq!(u, vec![(1, 5 * MINUTE), (0, 20 * MINUTE)]);
    }

    #[test]
    fn time_labels() {
        let e = timed(1, T0 + 20 * MINUTE, Some(T0 + 30 * MINUTE));
        assert_eq!(time_label(&e, T0, 0, HOUR), "10:20 – 10:30");
        assert_eq!(time_label(&e, T0, -3 * HOUR, HOUR), "07:20 – 07:30");
        assert_eq!(time_label(&e, T0, 0, 30 * SECOND), "10:20:00 – 10:30:00");
        assert_eq!(time_label(&e, T0, 0, DAY), "11-27 10:20 – 11-27 10:30");
        let tomorrow = timed(2, T0 + DAY, Some(T0 + DAY + HOUR));
        assert_eq!(time_label(&tomorrow, T0, 0, HOUR), "11-28 10:00 – 11:00");
        assert_eq!(
            first_line("\n  \n  Review notes \nmore"),
            Arc::from("Review notes")
        );
        assert_eq!(first_line("   "), Arc::from("Untitled event"));
    }
}
