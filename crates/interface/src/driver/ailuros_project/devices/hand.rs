//! Hand input from a calibrated camera head into Workspace input, admitted only by a current
//! registration and grant (Ailuros 16, the second Rust implementation checkbox: "Connect
//! `crates/hand-input` to Workspace input only with a current registration and grant").
//!
//! Each view keeps one [`InputGate`] (`lince_hand_input::registration`). The bound USB camera's
//! live session reads hands from its frames and offers them to the gate; only a gesture the gate
//! answers reaches the Workspace, as the same hand motion the Hand Camera sends
//! ([`crate::media::hand::Job::Motion`]). The gate answers nothing without a registration that is
//! current and granted:
//!
//! - **Current**: `Grant hand input` registers the installation the unit is bound under (the
//!   placement and its session) and the calibration revision of the transform selected for it.
//!   Without a selected transform there is no measured registration, and the grant is refused.
//! - **Granted**: the press is the grant, for [`GRANT_NS`]; it ends exclusive.
//!
//! `Revoke hand input` withdraws it, a new `Watch live` or a new transform needs a new grant,
//! and the local stop ends it with the capture. Every end cancels a drag in progress (the
//! Workspace is sent a cancel) and gives back the control-scope lease the grant took, counted in
//! [`lince_av::feed::observation::outstanding_in`].

use std::sync::{Arc, Mutex};

use lince_av::feed::observation::{Lease, Scope, SensorRef};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_hand_input::PointerGesture;
use lince_hand_input::registration::{Cancelled, InputGate, LeaseToken, Registration, Step};
use lince_stage::stage::input::HandMotion;

/// How long one press of `Grant hand input` grants input for: ten minutes.
pub(crate) const GRANT_NS: u64 = 10 * 60 * 1_000_000_000;

/// The gate of one view, shared with its USB camera session's thread.
pub(crate) type Gate = Arc<Mutex<InputGate>>;

/// The views' gates and the control-scope leases their grants took.
#[derive(Default)]
struct Hands(std::cell::RefCell<Vec<Held>>);

struct Held {
    item: ItemId,
    gate: Gate,
    leases: Vec<(LeaseToken, Lease)>,
    next: u64,
}

fn hands(w: &mut World) -> std::rc::Rc<Hands> {
    if let Some(found) = w.ext::<Hands>() {
        return found;
    }
    let made = std::rc::Rc::new(Hands::default());
    w.set_ext(made.clone());
    made
}

/// The gate of view `item`, made the first time it is asked for.
pub(crate) fn gate(w: &mut World, item: ItemId) -> Gate {
    let all = hands(w);
    let mut held = all.0.borrow_mut();
    if let Some(found) = held.iter().find(|h| h.item == item) {
        return found.gate.clone();
    }
    let gate = Gate::default();
    held.push(Held {
        item,
        gate: gate.clone(),
        leases: Vec::new(),
        next: 1,
    });
    gate
}

/// The registration `Grant hand input` puts in place for the unit bound under `installation`,
/// observed under the calibration revision `calibration`, at `now_ns`. `selected` says whether a
/// transform was selected for the installation: without one nothing measured registers it.
pub(crate) fn registration(
    installation: &str,
    calibration: &str,
    selected: bool,
    now_ns: u64,
) -> Result<Registration, String> {
    if !selected {
        return Err(
            "Grant hand input: no transform is selected for this installation, so no measured \
             registration exists. Fit transform and Select fitted transform first"
                .to_owned(),
        );
    }
    let registration =
        Registration::granted_until(installation, calibration, now_ns.saturating_add(GRANT_NS));
    if !registration.admits(now_ns) {
        return Err("Grant hand input: the registration names no installation or calibration".into());
    }
    Ok(registration)
}

/// Puts `registration` in place for view `item` and takes the control-scope lease its grant
/// holds. Answers how many leases the input path holds.
pub(crate) fn grant(
    w: &mut World,
    item: ItemId,
    registration: Registration,
    sensor: SensorRef,
    now_ns: u64,
) -> Result<usize, String> {
    let gate = gate(w, item);
    let all = hands(w);
    let mut held = all.0.borrow_mut();
    let Some(mine) = held.iter_mut().find(|h| h.item == item) else {
        return Err("Grant hand input: this view has no input gate".into());
    };
    let mut g = gate.lock().map_err(|_| "Grant hand input: the input gate failed")?;
    // The lease first: a grant whose use cannot be authorized puts nothing in place.
    let lease = Lease::take(Scope::Control, sensor, None)
        .ok_or("Grant hand input: the control scope is revoked")?;
    if !g.register(now_ns, registration) {
        return Err("Grant hand input: the registration is not current".into());
    }
    let token = LeaseToken(mine.next);
    mine.next += 1;
    g.hold(token);
    mine.leases.push((token, lease));
    Ok(g.leases())
}

/// How an end of input went: what the gate cancelled and how many leases went back.
fn ended(w: &mut World, item: ItemId, end: impl FnOnce(&mut InputGate) -> Cancelled) -> Cancelled {
    let all = hands(w);
    let mut held = all.0.borrow_mut();
    let Some(mine) = held.iter_mut().find(|h| h.item == item) else {
        return Cancelled::default();
    };
    let (cancelled, released) = match mine.gate.lock() {
        Ok(mut g) => {
            let cancelled = end(&mut *g);
            (cancelled, g.drain_released())
        }
        Err(_) => (Cancelled::default(), Vec::new()),
    };
    // The host releases exactly the tokens the gate gave back.
    mine.leases.retain(|(token, _)| !released.contains(token));
    drop(held);
    if cancelled.drag_cancelled {
        send(w, item, HandMotion::Cancel);
    }
    cancelled
}

/// `Revoke hand input`, a new live session or a new transform: the registration is withdrawn.
pub(crate) fn revoke(w: &mut World, item: ItemId) -> Cancelled {
    ended(w, item, InputGate::revoke)
}

/// The local stop: whatever is in progress ends and nothing starts again until a fresh grant.
pub(crate) fn stop(w: &mut World, item: ItemId) -> Cancelled {
    ended(w, item, InputGate::stop)
}

/// Sends one hand motion of view `item` to the Workspace, on its first display.
fn send(w: &mut World, item: ItemId, motion: HandMotion) {
    if let Some(adder) = w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone()) {
        adder.hand(crate::media::hand::Job::Motion {
            item,
            output: 0,
            motion,
            time: std::time::Instant::now(),
        });
    }
}

/// What the session thread needs to turn hands into Workspace input: the gate, and where its
/// gestures go.
#[derive(Clone)]
pub(crate) struct Input {
    pub(crate) gate: Gate,
    pub(crate) adder: crate::adding::Adder,
    pub(crate) item: ItemId,
}

impl Input {
    /// The view's input, when this window can send hand motions at all.
    pub(crate) fn of(w: &mut World, item: ItemId) -> Option<Input> {
        let adder = w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone())?;
        Some(Input {
            gate: gate(w, item),
            adder,
            item,
        })
    }

    /// Whether a registration is in place, so hands are worth reading at all.
    pub(crate) fn registered(&self) -> bool {
        self.gate
            .lock()
            .is_ok_and(|g| g.registration().is_some() && !g.stopped())
    }

    /// Offers hands seen in a frame captured at `observed_ns` to the gate at `now_ns`, and sends
    /// the Workspace whatever gesture it answers.
    pub(crate) fn offer(
        &self,
        now_ns: u64,
        observed_ns: u64,
        hands: &[lince_hand_input::HandObservation],
    ) {
        let gesture = match self.gate.lock() {
            Ok(mut g) => g.update(now_ns, Some(observed_ns), hands),
            Err(_) => Some(PointerGesture::Cancel),
        };
        let motion = match gesture {
            Some(PointerGesture::Begin(p)) => HandMotion::Begin(p),
            Some(PointerGesture::Update(p)) => HandMotion::Move(p),
            Some(PointerGesture::End(p)) => HandMotion::End(p),
            Some(PointerGesture::Cancel) => HandMotion::Cancel,
            Some(PointerGesture::Hover(_)) | None => return,
        };
        self.adder.hand(crate::media::hand::Job::Motion {
            item: self.item,
            output: 0,
            motion,
            time: std::time::Instant::now(),
        });
    }
}

/// The `Hand input` line: the registration and grant in place, the leases held and the newest
/// step of the input trace with the observation it was read from.
pub(crate) fn line(w: &mut World, item: ItemId, now_ns: u64) -> String {
    let gate = gate(w, item);
    let Ok(g) = gate.lock() else {
        return "unavailable · the input gate failed".to_owned();
    };
    let state = match g.registration() {
        Some(r) if r.admits(now_ns) => format!(
            "granted for {} under calibration {} for {} s more · {} control lease(s) held",
            r.installation,
            r.calibration,
            r.until_ns.saturating_sub(now_ns) / 1_000_000_000,
            g.leases()
        ),
        Some(r) => format!(
            "the grant for {} ended · press Grant hand input again",
            r.installation
        ),
        None if g.stopped() => "stopped by the local stop · a fresh grant is needed".to_owned(),
        None => "not granted · no hand reaches Workspace input".to_owned(),
    };
    match g.trace().last() {
        Some(step) => format!("{state} · last: {}", step_words(step, now_ns)),
        None => state,
    }
}

/// One step of the input trace in words: what it did and which observation caused it.
pub(crate) fn step_words(step: &Step, now_ns: u64) -> String {
    let what = match step.gesture {
        Some(PointerGesture::Begin(p)) => format!("began a drag at ({:.2}, {:.2})", p[0], p[1]),
        Some(PointerGesture::Update(p)) => format!("moved to ({:.2}, {:.2})", p[0], p[1]),
        Some(PointerGesture::End(p)) => format!("released at ({:.2}, {:.2})", p[0], p[1]),
        Some(PointerGesture::Cancel) => "cancelled the drag".to_owned(),
        Some(PointerGesture::Hover(p)) => format!("pointed at ({:.2}, {:.2})", p[0], p[1]),
        None => "did nothing".to_owned(),
    };
    let from = match step.observed_ns {
        Some(at) => format!(
            "read from a frame captured {} ms before",
            now_ns.saturating_sub(at) / 1_000_000
        ),
        None => "with no frame".to_owned(),
    };
    match step.cause {
        Some(cause) => format!("{what} because {} ({from})", cause.reason()),
        None => format!("{what} ({from})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_hand_input::HandObservation;

    const MS: u64 = 1_000_000;

    /// Ailuros 16: hands reach Workspace input only with a current registration and grant. No
    /// transform selected: no registration. Granted: a pinch begins a drag. Revoked mid-drag:
    /// the drag is cancelled, the control lease goes back and the next pinch does nothing.
    #[test]
    fn hand_input_needs_a_current_registration_and_grant() {
        let refused = registration("p/session-1", "U installed from 1 · no pose calibration", false, 0)
            .unwrap_err();
        assert!(refused.contains("no transform is selected"), "{refused}");
        let calibration = "U installed from 1 · pose calibration 0a1b2c3d4e5f";
        let r = registration("p/session-1", calibration, true, 5 * MS).expect("a registration");
        assert_eq!(r.until_ns, 5 * MS + GRANT_NS);

        let mut gate = InputGate::new();
        let pinch = [HandObservation {
            center: [0.5, 0.5],
            pointer: [0.5, 0.45],
            pinched: true,
        }];
        // Without the grant, nothing is answered.
        assert_eq!(gate.update(10 * MS, Some(10 * MS), &pinch), None);
        assert!(gate.register(10 * MS, r));
        let lease = Lease::take(Scope::Control, SensorRef::occurrence("p"), None).expect("a lease");
        gate.hold(LeaseToken(1));
        let mut answered = Vec::new();
        for step in 2..5u64 {
            let at = step * 10 * MS;
            answered.extend(gate.update(at, Some(at), &pinch));
        }
        // Two pinched frames in a row begin the drag; the first only hovers.
        assert!(gate.dragging(), "{answered:?}");
        assert!(matches!(
            answered.as_slice(),
            [PointerGesture::Hover(_), PointerGesture::Begin(_), PointerGesture::Update(_)]
        ));
        let cancelled = gate.revoke();
        assert!(cancelled.drag_cancelled && cancelled.leases_released == 1);
        assert_eq!(gate.drain_released(), vec![LeaseToken(1)]);
        // The host gives back the lease named by the token the gate released.
        lease.release();
        assert_eq!(gate.update(60 * MS, Some(60 * MS), &pinch), None);
        let last = gate.trace().last().copied().expect("a step");
        assert!(
            step_words(&last, 60 * MS).contains("no current registration and grant"),
            "{}",
            step_words(&last, 60 * MS)
        );
    }
}
