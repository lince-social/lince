
/// Invoked by the isolated native driver with Stage and Content wake counters.
/// No polling during the wall-clock interval, including in the control.
pub fn display_idle(control: bool, seconds: u64, read: impl Fn() -> [u64;3]) -> serde_json::Value {
    let mut bank = (!control).then(||Bank::arm(ADMISSION_LIMIT).unwrap());
    let initial = bank.as_ref().map_or(0, |b| b.clock.wakes());
    let begin = Instant::now();
    let before = read();
    std::thread::sleep(std::time::Duration::from_secs(seconds));
    let after = read();
    let elapsed = begin.elapsed();
    let (mut idle_wakes, mut evaluations, mut delivered, mut remaining) = (0,0,0,0);
    if let Some(b) = &mut bank {
        assert_eq!(b.clock.next_due(), Some(AT));
        b.run_until(AT - 1).unwrap();
        idle_wakes = b.clock.wakes() - initial;
        evaluations = b.evaluations;
        b.run_until(AT).unwrap();
        delivered = b.active_count();
        b.cancel();
        remaining = b.active_count();
        assert_eq!(b.clock.next_due(), None);
    }
    serde_json::json!({
        "control":control, "wall_ns":elapsed.as_nanos(), "kernel_wakes":idle_wakes,
        "initial":before, "final":after, "idle_evaluations":evaluations,
        "active_at_due":delivered, "remaining":remaining,
        "over_limit_refused":Bank::arm(ADMISSION_LIMIT+1).is_err(),
    })
}
