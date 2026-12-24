//! Workspace input from hands, admitted only by a current registration and grant (Ailuros 16
//! "A Workspace on the table": `institute/trails/final/ailuros/16-sensing.lingua`).
//!
//! ```text
//!  hands seen in a frame ──► InputGate::update(now_ns, observed_ns, hands)
//!                                 │  registration current and granted?
//!                                 │  frame fresh enough? hands unambiguous? focus held?
//!                                 ▼
//!                            PointerGesture (hover, begin, update, end, cancel)
//!                                 │
//!  InputGate::revoke() / stop() / focus_lost() ──► Cancelled { drag, leases released }
//! ```
//!
//! Two rules this module exists to keep:
//!
//! 1. **Input needs a current registration and grant.** [`InputGate::update`] answers nothing
//!    while [`Registration::admits`] is false. Revoking mid-drag cancels the drag and gives back
//!    every lease the input path held, in one call ([`InputGate::revoke`]).
//! 2. **The stop does not depend on the view.** [`InputGate::stop`] reads no projection, no
//!    display and no registration: it cancels and releases whatever is held, and it answers the
//!    same way when the projected view has disappeared. Losing the view must never take the stop
//!    away.
//!
//! A [`LeaseToken`] is this crate's handle on one media lease the host took for the input path.
//! `lince-hand-input` does not open media itself, so it names the leases rather than holding
//! them: cancelling drains the tokens into [`InputGate::drain_released`], and the host releases
//! exactly those. The count a test asserts is [`Cancelled::leases_released`].
//!
//! Times are integer nanoseconds on the host's monotonic clock.

use crate::{HandObservation, PointerGesture, PointerTracker};

/// How old the frame a gesture is read from may be, nanoseconds (Ailuros 16's synthetic 100 ms).
pub const STALE_NS: u64 = 100_000_000;
/// How close two hands may stand, in frame widths, before which hand is pointing is ambiguous.
pub const AMBIGUOUS: f32 = 0.08;
/// How many steps of the input trace are kept.
pub const TRACED: usize = 64;

/// A measured registration of the input surface, with the grant that lets it drive Workspace
/// input. Without a current one there is no input path at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    /// The installation the surface and the camera are registered on.
    pub installation: String,
    /// The calibration revision the registration was measured at. A new lens or a moved mount
    /// changes it, and the old registration no longer describes the surface.
    pub calibration: String,
    /// Whether input control was granted for it.
    pub granted: bool,
    /// When the grant ends, exclusive.
    pub until_ns: u64,
}

impl Registration {
    /// A granted registration lasting until `until_ns`.
    pub fn granted_until(installation: &str, calibration: &str, until_ns: u64) -> Registration {
        Registration {
            installation: installation.into(),
            calibration: calibration.into(),
            granted: true,
            until_ns,
        }
    }

    /// Whether this registration admits input at `now_ns`: granted, named, and not expired. An
    /// unknown calibration is no calibration, so it admits nothing.
    pub fn admits(&self, now_ns: u64) -> bool {
        self.granted
            && !self.installation.is_empty()
            && !self.calibration.is_empty()
            && now_ns < self.until_ns
    }
}

/// This crate's handle on one media lease the host took for the input path. The host maps it back
/// to the lease it holds; nothing here opens or holds media.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeaseToken(pub u64);

/// What a cancellation did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cancelled {
    /// Whether a drag was in progress and was cancelled.
    pub drag_cancelled: bool,
    /// How many leases the input path gave back. The host releases the tokens from
    /// [`InputGate::drain_released`].
    pub leases_released: usize,
}

/// Why input was cancelled or withheld. Every step of the trace carries one, so a person can see
/// which observation caused it (16: "Explain which observation caused each action").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// No registration, or not a current and granted one.
    Registration,
    /// The frame the gesture would be read from is older than the limit, or carries no capture
    /// time at all.
    Stale { age_ns: u64, limit_ns: u64 },
    /// Two hands stand too close for which one is pointing to be decided.
    Ambiguous,
    /// No usable hand in the frame.
    Occluded,
    FocusLost,
    /// The registration or the grant was withdrawn.
    Withdrawn,
    /// The local stop.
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

/// One step of the input trace: what happened, when, and which observation it was read from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub at_ns: u64,
    /// The capture time of the frame the hands were seen in, if one was given.
    pub observed_ns: Option<u64>,
    pub gesture: Option<PointerGesture>,
    pub cause: Option<Cause>,
}

/// The gate between hands seen in a frame and Workspace input.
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

    /// The registration as it stands.
    pub fn registration(&self) -> Option<&Registration> {
        self.registration.as_ref()
    }

    /// Puts a registration in place, and clears a previous local stop. Refused unless the
    /// registration is granted, named and not already expired at `now_ns`.
    pub fn register(&mut self, now_ns: u64, registration: Registration) -> bool {
        if !registration.admits(now_ns) {
            return false;
        }
        if self.registration.is_some() {
            // The new installation cannot inherit a drag, a partial pinch or a lease.
            self.revoke();
        }
        self.registration = Some(registration);
        self.stopped = false;
        true
    }

    /// Records one media lease the host took for this input path.
    pub fn hold(&mut self, token: LeaseToken) {
        if !self.held.contains(&token) {
            self.held.push(token);
        }
    }

    /// How many leases the input path holds.
    pub fn leases(&self) -> usize {
        self.held.len()
    }

    /// The tokens a cancellation gave back, taken once. The host releases exactly these.
    pub fn drain_released(&mut self) -> Vec<LeaseToken> {
        std::mem::take(&mut self.released)
    }

    /// Whether a drag is in progress.
    pub fn dragging(&self) -> bool {
        self.dragging
    }

    /// Whether the local stop has been pressed and no fresh registration has followed.
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// What happened, newest last.
    pub fn trace(&self) -> &[Step] {
        &self.trace
    }

    /// One frame of hands.
    ///
    /// `observed_ns` is the capture time of the frame they were seen in; `None` means the frame
    /// carries no capture time, which is not freshness and is refused exactly as a stale one is.
    /// Nothing is answered without a current registration and grant.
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

    /// Revoking the registration: the drag is cancelled and every lease the input path held is
    /// given back. Mid-drag this is the one call a test needs.
    pub fn revoke(&mut self) -> Cancelled {
        self.registration = None;
        self.end(Cause::Withdrawn)
    }

    /// The input focus going elsewhere.
    pub fn focus_lost(&mut self) -> Cancelled {
        self.registration = None;
        self.end(Cause::FocusLost)
    }

    /// The local stop control, reachable even if the projected view disappears.
    ///
    /// It reads no projection, no display and no registration: whatever is in progress is
    /// cancelled, every lease is given back, and nothing starts again until a fresh registration
    /// is put in place. Calling it with no view, no registration and no drag is not an error and
    /// still answers.
    pub fn stop(&mut self) -> Cancelled {
        self.stopped = true;
        self.registration = None;
        self.end(Cause::LocalStop)
    }

    fn admitted(&self, now_ns: u64) -> bool {
        self.registration.as_ref().is_some_and(|r| r.admits(now_ns))
    }

    fn end(&mut self, cause: Cause) -> Cancelled {
        // The tracker is disarmed, not merely cancelled: a hand still pinching when the grant
        // went must not pick the drag up again the moment one returns.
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

/// Whether two hands stand too close for which one is pointing to be decided.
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

    /// A gate with a current registration, two held leases and a drag in progress: two pinched
    /// frames begin the drag and a third carries it.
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

    /// 16: "revoke the registration mid-drag. Verify cancellation, lease release and absence of
    /// live access on reopen."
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
        // Reopening shows no live access: without a fresh registration nothing is answered.
        assert_eq!(gate.update(40 * MS, Some(40 * MS), &[hand(0.5, true)]), None);
        assert!(!gate.dragging());
        assert_eq!(
            gate.trace().last().and_then(|s| s.cause),
            Some(Cause::Registration)
        );
    }

    /// The stop needs no view, no registration and no drag: it answers all the same.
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
        // No gesture passes until a fresh registration is put in place.
        assert_eq!(gate.update(50 * MS, Some(50 * MS), &[hand(0.5, true)]), None);
        // With nothing registered, nothing held and no drag, it still answers.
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
        // A frame with no capture time is not fresh either.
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
