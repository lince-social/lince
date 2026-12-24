pub const SECOND: i64 = 1000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

pub fn countdown(ms: i64) -> String {
    let s = ms.max(0).saturating_add(999) / 1000;
    if s >= 3600 {
        format!("{}h {:02}m {:02}s", s / 3600, s / 60 % 60, s % 60)
    } else if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    lince_controls::schedule::civil_from_days(z)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    lince_controls::schedule::days_from_civil(y, m, d)
}

pub fn hms(ms: i64, offset_ms: i64) -> (u32, u32, u32) {
    let t = (ms + offset_ms).rem_euclid(DAY) / SECOND;
    ((t / 3600) as u32, (t / 60 % 60) as u32, (t % 60) as u32)
}

pub fn hh_mm(ms: i64, offset_ms: i64) -> String {
    let (h, m, _) = hms(ms, offset_ms);
    format!("{h:02}:{m:02}")
}

pub fn hh_mm_ss(ms: i64, offset_ms: i64) -> String {
    let (h, m, s) = hms(ms, offset_ms);
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdowns_round_up_to_the_second() {
        assert_eq!(countdown(3_723_000), "1h 02m 03s");
        assert_eq!(countdown(123_000), "2m 03s");
        assert_eq!(countdown(44_001), "45s");
        assert_eq!(countdown(0), "0s");
        assert_eq!(countdown(-5_000), "0s");
        assert_eq!(countdown(1), "1s");
    }

    #[test]
    fn clock_fields_of_an_instant() {
        let t = 1_795_773_600_000;
        assert_eq!(hh_mm_ss(t, 0), "10:00:00");
        assert_eq!(hh_mm(t, -3 * HOUR), "07:00");
        assert_eq!(civil_from_days(t.div_euclid(DAY)), (2026, 11, 27));
        assert_eq!(days_from_civil(2026, 11, 27), t.div_euclid(DAY));
    }
}
