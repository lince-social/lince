use std::rc::Rc;

use lince_content::world::World;

const CHECK_NS: u64 = 60_000_000_000;

pub fn offset_at(ms: i64) -> i32 {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map_or(0, |t| t.offset().local_minus_utc())
}

fn mark() -> (Option<String>, i32) {
    (
        crate::life::device_zone(),
        offset_at(chrono::Utc::now().timestamp_millis()),
    )
}

pub fn install(w: &mut World) {
    w.set_local_time(Rc::new(offset_at));
    keep(w, mark());
}

fn keep(w: &mut World, last: (Option<String>, i32)) {
    w.check_local_time_after(CHECK_NS, move |w| {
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

    use lince_content::harness::headless_content;
    use lince_content::reactive::RtExt;
    use std::cell::Cell;

    #[test]
    fn only_a_tracked_clock_keeps_the_zone_check_awake() {
        let (mut c, _block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let w = &mut c.w;
        install(w);
        let _ = w.local_offset_s(0);
        assert_eq!(w.next_timer(), None);
        assert!(!w.run_timers(u64::MAX));

        let shown = w.signal(true);
        let (scope, _) = w.scope(|w| {
            w.effect(move |w| {
                if w.get(shown) {
                    let _ = w.local_offset_s(0);
                }
            });
        });
        w.flush();
        let at = w.next_timer().expect("the first reader");
        w.set(shown, false);
        w.flush();
        assert_eq!(w.next_timer(), None);
        let unrelated = Rc::new(Cell::new(false));
        let fired = unrelated.clone();
        w.after(0, move |_| fired.set(true));
        assert!(w.run_timers(u64::MAX));
        assert!(unrelated.get());
        assert!(!w.run_timers(u64::MAX));

        w.set(shown, true);
        w.flush();
        assert_eq!(w.next_timer(), Some(at));
        assert!(w.run_timers(at));
        assert!(w.next_timer().is_some(), "one minute checks continue");
        w.dispose(scope);
        assert_eq!(w.next_timer(), None);
        assert!(!w.run_timers(u64::MAX));
    }

    #[test]
    fn a_changed_zone_refreshes_a_clock_when_the_reader_returns() {
        let (mut c, _block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let w = &mut c.w;
        w.set_local_time(Rc::new(|_| i32::MAX));
        keep(w, (None, i32::MAX));
        assert!(!w.run_timers(u64::MAX));

        let seen = Rc::new(Cell::new(0));
        let clock = seen.clone();
        w.effect(move |w| clock.set(w.local_offset_s(0)));
        w.flush();
        assert_eq!(seen.get(), i32::MAX);
        assert!(w.run_timers(u64::MAX));
        w.flush();
        assert_eq!(seen.get(), offset_at(0));
        assert!(w.next_timer().is_some());
    }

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
