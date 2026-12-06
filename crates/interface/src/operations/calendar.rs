//! The working calendar of the operational calculation (D13.8): working weekdays and holidays.
//! A plan's dates are calendar days counted from its first day; consumption, production and
//! transport run on working time, counted in working days from the start of the first working
//! day. An arrival on a day that is not worked counts from the next working day.

use super::quantity::Q;

/// The furthest calendar day a calendar answers for, from its first day.
pub const MAX_DAYS: u32 = 400;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Working weekdays and holidays from a first day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calendar {
    /// The first day, in days since 1970-01-01.
    pub epoch: i64,
    /// Which weekdays are worked, Monday first.
    pub working: [bool; 7],
    /// Holidays, as calendar days from the first day.
    pub holidays: Vec<u32>,
}

/// The month and day of `days` since 1970-01-01 (the proleptic Gregorian calendar).
fn month_day(days: i64) -> Option<(usize, i64)> {
    let z = days.checked_add(719_468)?;
    let era = (if z >= 0 { z } else { z.checked_sub(146_096)? }) / 146_097;
    let doe = z.checked_sub(era.checked_mul(146_097)?)?;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    Some((usize::try_from(month - 1).ok()?, day))
}

impl Calendar {
    /// Monday to Friday from `epoch`, with `holidays`.
    pub fn weekdays(epoch: i64, holidays: Vec<u32>) -> Calendar {
        Calendar {
            epoch,
            working: [true, true, true, true, true, false, false],
            holidays,
        }
    }

    /// The weekday of calendar day `day`, Monday 0 (1970-01-01 was a Thursday).
    fn weekday(&self, day: u32) -> usize {
        let days = self.epoch.saturating_add(i64::from(day)).saturating_add(3);
        usize::try_from(days.rem_euclid(7)).unwrap_or(0)
    }

    /// Whether calendar day `day` is worked.
    pub fn works(&self, day: u32) -> bool {
        self.working[self.weekday(day)] && !self.holidays.contains(&day)
    }

    /// The working index of the first working day at or after calendar day `day`: the working
    /// days before it.
    pub fn working_index(&self, day: u32) -> Option<u32> {
        let mut n = 0u32;
        for d in 0..=MAX_DAYS {
            if self.works(d) {
                if d >= day {
                    return Some(n);
                }
                n = n.checked_add(1)?;
            }
        }
        None
    }

    /// The calendar day of working index `w`.
    pub fn day_of(&self, w: u32) -> Option<u32> {
        let mut n = 0u32;
        for d in 0..=MAX_DAYS {
            if self.works(d) {
                if n == w {
                    return Some(d);
                }
                n = n.checked_add(1)?;
            }
        }
        None
    }

    /// The working time at which calendar day `day` starts to count.
    pub fn starts(&self, day: u32) -> Option<Q> {
        self.working_index(day).map(|w| Q::int(i128::from(w)))
    }

    /// Calendar day `day` as "Mon 14 Dec".
    pub fn date(&self, day: u32) -> String {
        let weekday = WEEKDAYS[self.weekday(day)];
        match month_day(self.epoch.saturating_add(i64::from(day))) {
            Some((month, d)) => format!("{weekday} {d} {}", MONTHS[month % 12]),
            None => format!("day {day}"),
        }
    }

    /// Working time `t` as the date of the working day it falls in, and the part of that day
    /// gone when it is not its start: "Mon 21 Dec", "Thu 24 Dec +0.15 d".
    pub fn when(&self, t: Q) -> String {
        let whole = t.floor();
        let day = u32::try_from(whole).ok().and_then(|w| self.day_of(w));
        let Some(day) = day else {
            return "beyond the calendar".to_string();
        };
        match t.minus(Q::int(whole)) {
            Some(part) if part.is_positive() => format!("{} +{} d", self.date(day), part.fixed(2)),
            _ => self.date(day),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monday 7 December 2026, with Friday 25 December a holiday.
    fn december() -> Calendar {
        Calendar::weekdays(20_794, vec![18])
    }

    #[test]
    fn weekends_and_holidays_are_not_worked() {
        let c = december();
        assert_eq!(c.date(0), "Mon 7 Dec");
        assert_eq!(c.date(18), "Fri 25 Dec");
        assert!(!c.works(5) && !c.works(6) && !c.works(18));
        // A Saturday arrival counts from Monday.
        assert_eq!(c.working_index(5), Some(5));
        assert_eq!(c.working_index(7), Some(5));
        assert_eq!(c.working_index(9), Some(7));
        assert_eq!(c.day_of(13), Some(17));
        // Thursday 24 December is followed by Monday 28 December.
        assert_eq!(c.day_of(14), Some(21));
        assert_eq!(c.when(Q::int(10)), "Mon 21 Dec");
        assert_eq!(c.when(Q::new(171, 13).unwrap()), "Thu 24 Dec +0.15 d");
        assert_eq!(c.date(25), "Fri 1 Jan");
    }
}
