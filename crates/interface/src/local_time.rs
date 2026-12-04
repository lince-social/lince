//! The device's local time zone for Content (`World::set_local_time`): Content has no time-zone
//! database, so what shows a clock time (the Command Castle's runs) reads the offset the Program
//! gives. Given at start, and again when the zone may have changed — the device's zone set anew,
//! or its offset now changed (a daylight saving change) —, looked at once a minute.

use std::rc::Rc;

use lince_content::world::World;

/// How often the zone is looked at: what a change of the device's zone waits at most.
const CHECK_NS: u64 = 60_000_000_000;

/// The local offset from UTC at instant `ms` (ms since 1970), in seconds east of UTC, from the
/// system's zone (`chrono::Local`: `TZ`, else `/etc/localtime`); 0 for an instant out of range.
pub fn offset_at(ms: i64) -> i32 {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map_or(0, |t| t.offset().local_minus_utc())
}

/// What tells a change of zone: the device's zone and its offset now.
fn mark() -> (Option<String>, i32) {
    (
        crate::life::device_zone(),
        offset_at(chrono::Utc::now().timestamp_millis()),
    )
}

/// Gives Content the local zone and keeps it current.
pub fn install(w: &mut World) {
    w.set_local_time(Rc::new(offset_at));
    keep(w, mark());
}

fn keep(w: &mut World, last: (Option<String>, i32)) {
    w.after(CHECK_NS, move |w| {
        let now = mark();
        if now != last {
            w.set_local_time(Rc::new(offset_at));
        }
        keep(w, now);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_is_the_systems_at_each_instant() {
        use chrono::TimeZone;
        for ms in [0, 1_795_824_000_000, 1_780_000_000_000] {
            let local = chrono::Local.timestamp_millis_opt(ms).unwrap();
            assert_eq!(offset_at(ms), local.offset().local_minus_utc());
        }
        assert_eq!(offset_at(i64::MAX), 0, "out of range: UTC");
    }
}
