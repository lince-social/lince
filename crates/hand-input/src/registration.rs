use crate::{HandObservation, PointerGesture, PointerTracker};

pub const STALE_NS: u64 = 100_000_000;
pub const AMBIGUOUS: f32 = 0.08;
pub const TRACED: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    pub installation: String,
    pub calibration: String,
    pub granted: bool,
    pub until_ns: u64,
}

impl Registration {
    pub fn granted_until(installation: &str, calibration: &str, until_ns: u64) -> Registration {
        Registration {
            installation: installation.into(),
            calibration: calibration.into(),
            granted: true,
            until_ns,
        }
    }

    pub fn admits(&self, now_ns: u64) -> bool {
        self.granted
            && !self.installation.is_empty()
            && !self.calibration.is_empty()
            && now_ns < self.until_ns
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeaseToken(pub u64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cancelled {
    pub drag_cancelled: bool,
    pub leases_released: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Registration,
    Stale { age_ns: u64, limit_ns: u64 },
    Ambiguous,
    Occluded,
    FocusLost,
    Withdrawn,
    LocalStop,
}

impl Cause {
    pub fn reason(self) -> &'static str {
        match self {
            Cause::Registration => "no current registration and grant for this surface",
            Cause::Stale { .. } => "the frame the gesture reads from is older than the limit",
            Cause::Ambiguous => "two hands stand too close to say which is pointing",
            Cause::Occluded => "no usable hand in the frame",
            Cause::FocusLost => "the input focus was lost",
            Cause::Withdrawn => "the registration or the grant was withdrawn",
            Cause::LocalStop => "the local stop was pressed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub at_ns: u64,
    pub observed_ns: Option<u64>,
    pub gesture: Option<PointerGesture>,
    pub cause: Option<Cause>,
}

#[derive(Debug, Default)]
pub struct InputGate {
    registration: Option<Registration>,
    tracker: PointerTracker,
    dragging: bool,
    held: Vec<LeaseToken>,
    released: Vec<LeaseToken>,
    trace: Vec<Step>,
    stopped: bool,
}

impl InputGate {
    pub fn new() -> InputGate {
        InputGate::default()
    }

    pub fn registration(&self) -> Option<&Registration> {
        self.registration.as_ref()
    }

    pub fn register(&mut self, now_ns: u64, registration: Registration) -> bool {
        if !registration.admits(now_ns) {
            return false;
        }
        if self.registration.is_some() {
            self.revoke();
        }
        self.registration = Some(registration);
        self.stopped = false;
        true
    }

    pub fn hold(&mut self, token: LeaseToken) {
        if !self.held.contains(&token) {
            self.held.push(token);
        }
    }

    pub fn leases(&self) -> usize {
        self.held.len()
    }

    pub fn drain_released(&mut self) -> Vec<LeaseToken> {
        std::mem::take(&mut self.released)
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    pub fn trace(&self) -> &[Step] {
        &self.trace
    }

    pub fn update(
        &mut self,
        now_ns: u64,
        observed_ns: Option<u64>,
        hands: &[HandObservation],
    ) -> Option<PointerGesture> {
        if self.stopped || !self.admitted(now_ns) {
            return self.cancel(now_ns, observed_ns, Cause::Registration);
        }
        let age = observed_ns.and_then(|at| now_ns.checked_sub(at)).unwrap_or(u64::MAX);
        if age > STALE_NS {
            return self.cancel(
                now_ns,
                observed_ns,
                Cause::Stale {
                    age_ns: age,
                    limit_ns: STALE_NS,
                },
            );
        }
        if hands.is_empty() {
            return self.cancel(now_ns, observed_ns, Cause::Occluded);
        }
        if ambiguous(hands) {
            return self.cancel(now_ns, observed_ns, Cause::Ambiguous);
        }
        let gesture = self.tracker.update(hands);
        self.dragging = matches!(
            gesture,
            Some(PointerGesture::Begin(_) | PointerGesture::Update(_))
        );
        self.record(Step {
            at_ns: now_ns,
            observed_ns,
            gesture,
            cause: None,
        });
        gesture
    }

    pub fn revoke(&mut self) -> Cancelled {
        self.registration = None;
        self.end(Cause::Withdrawn)
    }

    pub fn focus_lost(&mut self) -> Cancelled {
        self.registration = None;
        self.end(Cause::FocusLost)
    }

    pub fn stop(&mut self) -> Cancelled {
        self.stopped = true;
        self.registration = None;
        self.end(Cause::LocalStop)
    }

    fn admitted(&self, now_ns: u64) -> bool {
        self.registration.as_ref().is_some_and(|r| r.admits(now_ns))
    }

    fn end(&mut self, cause: Cause) -> Cancelled {
        let cancelled = self.tracker.cancel();
        self.tracker.disarm();
        let drag_cancelled = self.dragging || cancelled.is_some();
        self.dragging = false;
        let mut given = std::mem::take(&mut self.held);
        let leases_released = given.len();
        self.released.append(&mut given);
        self.record(Step {
            at_ns: 0,
            observed_ns: None,
            gesture: drag_cancelled.then_some(PointerGesture::Cancel),
            cause: Some(cause),
        });
        Cancelled {
            drag_cancelled,
            leases_released,
        }
    }

    fn cancel(
        &mut self,
        now_ns: u64,
        observed_ns: Option<u64>,
        cause: Cause,
    ) -> Option<PointerGesture> {
        let gesture = self.tracker.cancel();
        self.dragging = false;
        self.record(Step {
            at_ns: now_ns,
            observed_ns,
            gesture,
            cause: Some(cause),
        });
        gesture
    }

    fn record(&mut self, step: Step) {
        self.trace.push(step);
        while self.trace.len() > TRACED {
            self.trace.remove(0);
        }
    }
}

fn ambiguous(hands: &[HandObservation]) -> bool {
    for (i, a) in hands.iter().enumerate() {
        for b in hands.iter().skip(i + 1) {
            let apart = (a.center[0] - b.center[0]).hypot(a.center[1] - b.center[1]);
            if !apart.is_finite() || apart < AMBIGUOUS {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn hand(x: f32, pinched: bool) -> HandObservation {
        HandObservation {
            center: [x, 0.5],
            pointer: [x, 0.45],
            pinched,
        }
    }

    fn dragging() -> InputGate {
        let mut gate = InputGate::new();
        assert!(gate.register(
            0,
            Registration::granted_until("table", "revision 3", 10_000 * MS)
        ));
        gate.hold(LeaseToken(1));
        gate.hold(LeaseToken(2));
        for step in 0..3u64 {
            let at = step * 10 * MS;
            gate.update(at, Some(at), &[hand(0.5, true)]);
        }
        assert!(gate.dragging(), "a drag is in progress");
        gate
    }

    #[test]
    fn revoking_mid_drag_cancels_it_and_releases_its_leases() {
        let mut gate = dragging();
        let cancelled = gate.revoke();
        assert_eq!(
            cancelled,
            Cancelled {
                drag_cancelled: true,
                leases_released: 2
            }
        );
        assert_eq!(gate.leases(), 0);
        assert_eq!(gate.drain_released(), vec![LeaseToken(1), LeaseToken(2)]);
        assert_eq!(gate.drain_released(), Vec::new(), "taken once");
        assert_eq!(gate.update(40 * MS, Some(40 * MS), &[hand(0.5, true)]), None);
        assert!(!gate.dragging());
        assert_eq!(
            gate.trace().last().and_then(|s| s.cause),
            Some(Cause::Registration)
        );
    }

    #[test]
    fn the_local_stop_works_with_the_view_absent() {
        let mut gate = dragging();
        let stopped = gate.stop();
        assert_eq!(
            stopped,
            Cancelled {
                drag_cancelled: true,
                leases_released: 2
            }
        );
        assert!(gate.stopped() && !gate.dragging());
        assert_eq!(gate.update(50 * MS, Some(50 * MS), &[hand(0.5, true)]), None);
        let mut bare = InputGate::new();
        assert_eq!(bare.stop(), Cancelled::default());
    }

    #[test]
    fn a_stale_frame_and_ambiguous_hands_each_cancel_with_their_reason() {
        let mut gate = dragging();
        gate.update(200 * MS, Some(50 * MS), &[hand(0.5, true)]);
        assert_eq!(
            gate.trace().last().and_then(|s| s.cause),
            Some(Cause::Stale {
                age_ns: 150 * MS,
                limit_ns: STALE_NS
            })
        );
        gate.update(
            220 * MS,
            Some(220 * MS),
            &[hand(0.50, true), hand(0.52, true)],
        );
        assert_eq!(
            gate.trace().last().and_then(|s| s.cause),
            Some(Cause::Ambiguous)
        );
        gate.update(230 * MS, None, &[hand(0.5, true)]);
        assert!(matches!(
            gate.trace().last().and_then(|s| s.cause),
            Some(Cause::Stale { .. })
        ));
    }

    #[test]
    fn a_future_hand_frame_or_a_new_registration_cannot_carry_a_drag() {
        let pinch = [hand(0.5, true)];
        let mut gate = dragging();
        assert_eq!(gate.update(25 * MS, Some(25 * MS + 1), &pinch), Some(PointerGesture::Cancel));
        assert!(matches!(gate.trace().last().and_then(|s| s.cause), Some(Cause::Stale { .. })));
        assert!(!gate.dragging());

        let mut gate = dragging();
        let new = Registration::granted_until("other table", "revision 1", 500 * MS);
        assert!(gate.register(45 * MS, new));
        assert_eq!(gate.drain_released(), vec![LeaseToken(1), LeaseToken(2)]);
        for t in [50 * MS, 60 * MS, 70 * MS] {
            assert!(!matches!(gate.update(t, Some(t), &pinch), Some(
                PointerGesture::Begin(_) | PointerGesture::Update(_) | PointerGesture::End(_)
            )));
        }
        assert!(!gate.dragging());

        let mut gate = dragging();
        assert_eq!(gate.focus_lost(), Cancelled { drag_cancelled: true, leases_released: 2 });
        assert!(gate.registration().is_none());
        assert_eq!(gate.update(25 * MS, Some(25 * MS), &pinch), None);
        assert_eq!(gate.trace().last().and_then(|s| s.cause), Some(Cause::Registration));
    }

    #[test]
    fn an_ungranted_or_expired_registration_admits_nothing() {
        let mut registration = Registration::granted_until("table", "revision 3", 100 * MS);
        assert!(registration.admits(0));
        assert!(!registration.admits(100 * MS), "the grant ends exclusive");
        registration.granted = false;
        assert!(!registration.admits(0));
        registration.granted = true;
        registration.calibration.clear();
        assert!(
            !registration.admits(0),
            "an unknown calibration is no calibration"
        );
    }
}
