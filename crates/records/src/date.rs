//! Civil dates as day counts since 1970-01-01, as the Record store keeps `start_date` and
//! `due_date` (`Value::Date`), and their `YYYY-MM-DD` text (H. Hinnant's algorithms).

/// The `YYYY-MM-DD` text of a day count.
pub fn iso(days: i32) -> String {
    let z = i64::from(days) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The day count of a `YYYY-MM-DD` text (also the date part of a timestamp), if it is one.
pub fn parse_iso(text: &str) -> Option<i32> {
    let date = text.get(..10)?;
    let b = date.as_bytes();
    if !date.is_ascii() || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = (
        date[..4].parse::<i64>().ok()?,
        date[5..7].parse::<i64>().ok()?,
        date[8..10].parse::<i64>().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i32::try_from(era * 146_097 + doe - 719_468).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_both_ways() {
        assert_eq!(parse_iso("1970-01-01"), Some(0));
        assert_eq!(parse_iso("2026-11-27"), Some(20_784));
        assert_eq!(parse_iso("2026-11-27T09:00:00-03:00"), Some(20_784));
        assert_eq!(parse_iso("not a date"), None);
        assert_eq!(parse_iso("2026-13-01"), None);
        for d in [-700_000, -1, 0, 59, 60, 11_016, 11_017, 20_784, 2_932_896] {
            assert_eq!(parse_iso(&iso(d)), Some(d), "{}", iso(d));
        }
        assert_eq!(iso(20_784), "2026-11-27");
    }
}
