use std::sync::{Arc, Mutex};

use lince_av::feed::observation::{Capture, Lease, Scope, SensorRef};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_hand_input::PointerGesture;
use lince_hand_input::registration::{Cancelled, InputGate, LeaseToken, Registration, Step};
use lince_stage::stage::input::HandMotion;

pub(crate) const GRANT_NS: u64 = 10 * 60 * 1_000_000_000;

type Gate = Arc<Mutex<Control>>;

#[derive(Default)]
struct Control {
    input: InputGate,
    grant: Option<Grant>,
}

struct Grant {
    token: LeaseToken,
    lease: Arc<Lease>,
    since_ns: u64,
}

impl Control {
    fn end(&mut self, end: impl FnOnce(&mut InputGate) -> Cancelled) -> Cancelled {
        let cancelled = end(&mut self.input);
        let released = self.input.drain_released();
        if let Some(grant) = self.grant.take() {
            debug_assert_eq!(released, [grant.token]);
        }
        cancelled
    }

    fn authorize(&mut self, token: LeaseToken, live: bool, now: u64) -> Result<bool, Cancelled> {
        let Some(grant) = &self.grant else { return Ok(false) };
        if grant.token != token {
            return Ok(false);
        }
        if live && grant.lease.current() && now >= grant.since_ns
            && self.input.registration().is_some_and(|r| r.admits(now))
            && !self.input.stopped()
        {
            return Ok(true);
        }
        Err(self.end(InputGate::revoke))
    }
}

#[derive(Default)]
struct Hands(std::cell::RefCell<Vec<(ItemId, Path)>>);

#[derive(Default)]
pub(crate) struct Path {
    gate: Gate,
    trace: Trace,
    next: u64,
    mapping: Option<Mapping>,
    invalidated: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mapping {
    pub(crate) placement: String,
    pub(crate) object: lince_ailuros_project::objects::ObjectRef,
}

impl Drop for Path {
    fn drop(&mut self) {
        self.end(InputGate::revoke);
    }
}

impl Path {
    pub(crate) fn grant(
        &mut self,
        registration: Registration,
        sensor: SensorRef,
        now_ns: u64,
    ) -> Result<usize, String> {
        let mut g = self
            .gate
            .lock()
            .map_err(|_| "Grant hand input: the input gate failed")?;
        if g.grant.is_some() {
            return Err("Grant hand input: withdraw the existing grant first".into());
        }
        let lease = Lease::take(Scope::Control, sensor, None)
            .ok_or("Grant hand input: the control scope is revoked")?;
        if !g.input.register(now_ns, registration) {
            return Err("Grant hand input: the registration is not current".into());
        }
        self.next += 1;
        let token = LeaseToken(self.next);
        g.input.hold(token);
        g.grant = Some(Grant { token, lease: Arc::new(lease), since_ns: now_ns });
        Ok(g.input.leases())
    }

    pub(crate) fn end(&mut self, end: impl FnOnce(&mut InputGate) -> Cancelled) -> Cancelled {
        self.gate.lock().unwrap_or_else(|p| p.into_inner()).end(end)
    }

    pub(crate) fn map(&mut self, mapping: Mapping) {
        self.mapping = Some(mapping);
        self.invalidated = None;
    }

    pub(crate) fn mapping(&self) -> Option<(Mapping, Registration)> {
        let registration = self.gate.lock().ok()?.input.registration().cloned()?;
        Some((self.mapping.clone()?, registration))
    }

    pub(crate) fn invalidate(&mut self, why: String) -> Cancelled {
        let cancelled = self.end(InputGate::revoke);
        self.mapping = None;
        self.invalidated = Some(why);
        cancelled
    }

    pub(crate) fn invalidated(&self) -> Option<&str> {
        self.invalidated.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn leases(&self) -> usize {
        usize::from(self.gate.lock().unwrap().grant.is_some())
    }
}

fn path<T>(w: &mut World, item: ItemId, with: impl FnOnce(&mut Path) -> T) -> T {
    let all = match w.ext::<Hands>() {
        Some(found) => found,
        None => {
            let made = std::rc::Rc::new(Hands::default());
            w.set_ext(made.clone());
            made
        }
    };
    let mut paths = all.0.borrow_mut();
    let at = match paths.iter().position(|(i, _)| *i == item) {
        Some(at) => at,
        None => {
            paths.push((item, Path::default()));
            paths.len() - 1
        }
    };
    with(&mut paths[at].1)
}

fn gate(w: &mut World, item: ItemId) -> Gate {
    path(w, item, |p| p.gate.clone())
}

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

pub(crate) fn grant(
    w: &mut World,
    item: ItemId,
    registration: Registration,
    sensor: SensorRef,
    now_ns: u64,
) -> Result<usize, String> {
    if path(w, item, |p| p.gate.lock().is_ok_and(|g| g.grant.is_some())) {
        revoke(w, item);
    }
    path(w, item, |p| p.grant(registration, sensor, now_ns))
}

fn ended(w: &mut World, item: ItemId, end: impl FnOnce(&mut InputGate) -> Cancelled) -> Cancelled {
    let cancelled = path(w, item, |p| p.end(end));
    if cancelled.drag_cancelled || cancelled.leases_released > 0 {
        send(w, item, HandMotion::Cancel);
    }
    cancelled
}

pub(crate) fn revoke(w: &mut World, item: ItemId) -> Cancelled {
    ended(w, item, InputGate::revoke)
}

pub(crate) fn mapped(w: &mut World, item: ItemId, mapping: Mapping) {
    path(w, item, |p| p.map(mapping));
}

pub(crate) fn mapping(w: &mut World, item: ItemId) -> Option<(Mapping, Registration)> {
    path(w, item, |p| p.mapping())
}

pub(crate) fn invalidate(w: &mut World, item: ItemId, why: String) -> Cancelled {
    let cancelled = path(w, item, |p| p.invalidate(why));
    if cancelled.drag_cancelled || cancelled.leases_released > 0 {
        send(w, item, HandMotion::Cancel);
    }
    cancelled
}

pub(crate) fn stop(w: &mut World, item: ItemId) -> Cancelled {
    ended(w, item, InputGate::stop)
}

fn send(w: &mut World, item: ItemId, motion: HandMotion) {
    if let Ok(Some(route))=crate::canvas_host::physical::stationary::route(w,item) {
        route.cancel();
    }
    if let Some(adder) = w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone()) {
        adder.hand(crate::media::hand::Job::Motion {
            item,
            output: 0,
            motion,
            time: std::time::Instant::now(),
        });
    }
}

#[cfg(test)]
fn gesture(
    gate: &Gate,
    captured: &Capture,
    hands: &[lince_hand_input::HandObservation],
) -> Option<HandMotion> {
    update(&mut gate.lock().unwrap().input, captured, hands)
}

fn update(
    gate: &mut InputGate,
    captured: &Capture,
    hands: &[lince_hand_input::HandObservation],
) -> Option<HandMotion> {
    let now_ns = lince_wire::time::now_ns();
    let observed = if captured.unbounded_because().is_none() && captured.monotonic_ns <= now_ns {
        captured.monotonic_ns.checked_sub(captured.error_ns)
    } else {
        None
    };
    match gate.update(now_ns, observed, hands) {
        Some(PointerGesture::Begin(p)) => Some(HandMotion::Begin(p)),
        Some(PointerGesture::Update(p)) => Some(HandMotion::Move(p)),
        Some(PointerGesture::End(p)) => Some(HandMotion::End(p)),
        Some(PointerGesture::Cancel) => Some(HandMotion::Cancel),
        Some(PointerGesture::Hover(p)) => Some(HandMotion::Hover(p)),
        None => None,
    }
}

type Trace = Arc<Mutex<std::collections::VecDeque<String>>>;

fn record(trace: &Trace, message: String) {
    if let Ok(mut trace) = trace.lock() {
        if trace.len() == 48 { trace.pop_front(); }
        trace.push_back(message);
    }
}

pub(super) fn trace(w: &mut World, item: ItemId) -> String {
    let trace = path(w, item, |p| p.trace.clone());
    let Ok(messages) = trace.lock() else { return "Input trace unavailable".into() };
    if messages.is_empty() {return "No live hand observations in this view.".into()}
    messages.iter().rev().take(8).cloned().collect::<Vec<_>>().join("\n")
}

#[derive(Clone)]
pub(crate) struct Input {
    gate: Gate,
    pub(super) token: LeaseToken,
    pub(crate) adder: crate::adding::Adder,
    pub(crate) item: ItemId,
    lease: std::sync::Weak<Lease>,
    until: u64,
    installation: String,
    trace: Trace,
    surface: Option<crate::canvas_host::physical::stationary::Route>,
}

impl Input {
    pub(crate) fn of(w: &mut World, item: ItemId) -> Result<Input,String> {
        let adder = w.ext::<crate::store::Placing>().and_then(|p| p.adder.clone())
            .ok_or("Workspace input is unavailable")?;
        let surface = crate::canvas_host::physical::stationary::route(w, item)?;
        path(w, item, |p| {
            let gate = p.gate.clone();
            let control = gate.lock().map_err(|_| "The input gate failed")?;
            let r = control.input.registration().ok_or("A current registration is required")?;
            let grant = control.grant.as_ref().ok_or("A control lease is required")?;
            Ok(Input {
                gate: gate.clone(), adder, item, surface,
                token: grant.token, lease: Arc::downgrade(&grant.lease),
                until: r.until_ns, installation: r.installation.clone(), trace: p.trace.clone(),
            })
        })
    }

    fn current(&self) -> Option<std::sync::MutexGuard<'_, Control>> {
        let live = self.surface.as_ref().is_none_or(|r| r.live());
        let mut control = self.gate.lock().ok()?;
        match control.authorize(self.token, live, lince_wire::time::now_ns()) {
            Ok(true) => Some(control),
            Ok(false) => None,
            Err(_) => {
                self.cancel("registration expired or revoked");
                None
            }
        }
    }

    pub(crate) fn registered(&self) -> bool {
        self.current().is_some()
    }

    pub(super) fn stalled(&self) {
        if let Some(mut control) = self.current() {
            update(&mut control.input, &Capture::unbounded(0, 0), &[]);
            self.cancel("no fresh camera frame");
        }
    }

    pub(crate) fn offer(&self, sequence:u64, captured: &Capture, hands: &[lince_hand_input::HandObservation], confidence:f32) -> Option<[f32;2]> {
        let mut control = self.current()?;
        let grant = control.grant.as_ref()?;
        if let Some(reason) = captured.unbounded_because() {
            update(&mut control.input, captured, &[]);
            self.cancel(&format!("frame {sequence} · {reason}"));
            return None;
        }
        if captured.earliest_ns() < grant.since_ns {
            update(&mut control.input, &Capture::unbounded(0, 0), &[]);
            self.cancel(&format!("frame {sequence} · capture predates the grant"));
            return None;
        }
        let motion = update(&mut control.input, captured, hands);
        let step = control.input.trace().last().copied();
        let now = lince_wire::time::now_ns();
        let action = step.map_or_else(||"input gate unavailable".to_owned(), |step|step_words(&step,now));
        let source = format!("{} · frame {sequence} at {} ns ± {} ns · {action}",self.installation,captured.monotonic_ns,captured.error_ns);
        let motion = match motion {
            Some(motion) => motion,
            None if step.is_some_and(|s|s.cause.is_some()) => HandMotion::Cancel,
            None => {record(&self.trace, source); return None;}
        };
        let point=match motion {
            HandMotion::Hover(p) | HandMotion::Begin(p) | HandMotion::Move(p) | HandMotion::End(p) => Some(p),
            _=>None,
        };
        let trace=self.trace.clone();
        let earliest=captured.earliest_ns();
        let frame=crate::media::hand::Observation{
            item:self.item,motion,sequence,confidence,
            authority:crate::media::hand::Authority{lease:self.lease.clone(),focus:None,until_ns:self.until,captured_ns:earliest},
            reply:Box::new(move|result|{
                let delay=lince_wire::time::now_ns().saturating_sub(earliest);
                record(&trace,format!("{source} · {result} · capture to decision ≤ {:.1} ms",delay as f64/1e6));
            }),
        };
        if !self.adder.hand(crate::media::hand::Job::Observed(Box::new(frame),self.surface.clone())) {
            record(&self.trace,format!("Frame {sequence} · Workspace input closed"));
            return None;
        }
        point
    }

    fn cancel(&self, reason:&str) {
        record(&self.trace, format!("{} · cancelled · {reason}", self.installation));
        self.adder.hand(crate::media::hand::Job::Motion {
            item:self.item, output:0,motion:HandMotion::Cancel,time:std::time::Instant::now(),
        });
        if let Some(route)=&self.surface {route.cancel();}
    }
}

pub(crate) fn line(w: &mut World, item: ItemId, now_ns: u64) -> String {
    let gate = gate(w, item);
    let invalidated = path(w, item, |p| p.invalidated().map(str::to_owned));
    let Ok(control) = gate.lock() else {
        return "unavailable · the input gate failed".to_owned();
    };
    let g = &control.input;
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
    let state = match invalidated {
        Some(why) => format!(
            "{state} · the surface mapping was invalidated: {why}. Calibrate again and press \
             Grant hand input"
        ),
        None => state,
    };
    match g.trace().last() {
        Some(step) => format!("{state} · last: {}", step_words(step, now_ns)),
        None => state,
    }
}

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
    use super::super::tests::{install, place};
    use super::super::{Bench, bind_in, live_state};
    use super::*;
    use crate::driver::camera_feeds::live;
    use engine::ailuros::receiver::Timing;
    use lince_ailuros::bench::{Bindings, Candidate, Device, PATH, Profile, Stream};
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
    use lince_ailuros_project::session::{SaveOutcome, Seed, Session};
    use lince_av::feed::observation::{Usable, outstanding_in};
    use lince_hand_input::HandObservation;
    use lince_wire::time::test_clock::{self, VirtualClock};

    const MS: u64 = 1_000_000;

    static TURN: Mutex<()> = Mutex::new(());

    fn turn() -> std::sync::MutexGuard<'static, ()> {
        TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn sensor_validity() {
        let _turn = turn();
        let clock = VirtualClock::new();
        test_clock::install(Some(clock.clone()));
        clock.advance(1_000 * MS);

        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [camera] = <[ObjectRef; 1]>::try_from(place(&mut session, 1)).expect("a placement");
        install(&mut session, &camera, "U-1", 1);
        let board = Candidate::Karma(Device {
            uid: "e_a".into(),
            name: "A".into(),
            signal: "r_e_a".into(),
            stream: Some(Stream {
                value_type: "jpeg".into(),
                upstream: false,
            }),
        });
        bind_in(&mut session, &camera, Profile::GoouuuEsp32S3Cam, &board).expect("bound");
        let dir = tempfile::tempdir().expect("a scratch directory");
        let saved = dir.path().join("Bench.ailuros");
        let outcome = session
            .save_revision(&saved, Expectation::absent())
            .expect("the save");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
        drop(session);
        let mut archive = Archive::open_path(&saved).expect("the archive opens");
        let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
        drop(archive);
        let ObjectKey::Placement(slot) = &camera.key else {
            panic!("not a placement")
        };
        let id = slot.to_string();
        let binding = Bindings::read(reopened.bytes_of(PATH))
            .expect("the record reads")
            .of(&id)
            .cloned()
            .expect("the binding is kept");
        assert_eq!(binding.unit, "U-1");

        let before = outstanding_in(Scope::Control);
        let bench = Bench::default();
        assert_eq!(
            live_state(&bench, 1, reopened.project(), &id, binding.session, None),
            "present and inactive · binding and reopening enable nothing"
        );
        let fresh_window = Path::default();
        assert!(fresh_window.gate.lock().expect("the gate").input.registration().is_none());
        let record = String::from_utf8_lossy(reopened.bytes_of(PATH).expect("the record"));
        assert!(!record.contains("\"granted\"") && !record.contains("lease"), "{record}");

        let now = lince_wire::time::now_ns();
        assert_eq!(now, clock.now());
        let bound = live::Bound {
            binding,
            content_type: "image/jpeg".into(),
            limit_ns: 100 * MS,
            calibration: "U-1 installed from 1 · no pose calibration".into(),
        };
        let timing = |age_ms: u64, error_ms: u64| Timing {
            device_ns: now - age_ms * MS - 250 * MS,
            monotonic_ns: now - age_ms * MS,
            offset_ns: 250_000_000,
            drift_ppm: 0.0,
            error_ns: error_ms * MS,
        };
        let sensor = || SensorRef::occurrence("Bench ▸ Camera pod 1").with_unit("U-1");
        let admitted = live::observation(sensor(), "slot/session-1", &bound, 41, &timing(90, 5));
        assert_eq!(admitted.usable(now, 100 * MS), Usable::Yes);
        assert_eq!(admitted.calibration, "U-1 installed from 1 · no pose calibration");
        assert_eq!(
            (admitted.validity.from_ns, admitted.validity.to_ns),
            (now - 95 * MS, now + 15 * MS)
        );
        let refused = live::observation(sensor(), "slot/session-1", &bound, 42, &timing(98, 5));
        assert_eq!(
            refused.usable(now, 100 * MS),
            Usable::Stale {
                age_ns: 103 * MS,
                limit_ns: 100 * MS
            }
        );

        let pinch = [HandObservation {
            center: [0.5, 0.5],
            pointer: [0.5, 0.45],
            pinched: true,
        }];
        let aged = |age_ms: u64| Capture::local(lince_wire::time::now_ns() - age_ms * MS, 5 * MS);
        let mut path = Path::default();
        assert!(gesture(&path.gate, &aged(90), &pinch).is_none());
        let registration = registration(
            "slot/session-1",
            "U-1 installed from 1 · pose calibration 0a1b2c3d4e5f",
            true,
            clock.now(),
        )
        .expect("a registration");
        assert_eq!(
            path.grant(registration, sensor(), clock.now()),
            Ok(1),
            "the grant holds one control lease"
        );
        assert_eq!(outstanding_in(Scope::Control), before + 1);
        clock.advance(10 * MS);
        assert!(gesture(&path.gate, &aged(98), &pinch).is_none());
        let step = *path.gate.lock().expect("the gate").input.trace().last().expect("a step");
        assert_eq!(
            step.cause,
            Some(lince_hand_input::registration::Cause::Stale {
                age_ns: 103 * MS,
                limit_ns: 100 * MS
            })
        );
        let mut motions = Vec::new();
        for _ in 0..3 {
            clock.advance(10 * MS);
            motions.push(gesture(&path.gate, &aged(90), &pinch));
        }
        assert!(
            matches!(
                motions.as_slice(),
                [Some(HandMotion::Hover(_)), Some(HandMotion::Begin(_)), Some(HandMotion::Move(_))]
            ),
            "{motions:?}"
        );

        let cancelled = path.end(InputGate::revoke);
        assert!(cancelled.drag_cancelled, "{cancelled:?}");
        assert_eq!(cancelled.leases_released, 1);
        assert_eq!(path.leases(), 0);
        assert_eq!(outstanding_in(Scope::Control), before);
        clock.advance(10 * MS);
        assert!(gesture(&path.gate, &aged(90), &pinch).is_none());
        let step = *path.gate.lock().expect("the gate").input.trace().last().expect("a step");
        assert_eq!(
            step.cause,
            Some(lince_hand_input::registration::Cause::Registration)
        );

        assert!(gesture(&fresh_window.gate, &aged(90), &pinch).is_none());
        test_clock::install(None);
    }

    #[test]
    fn hand_input_needs_a_current_registration_and_grant() {
        let _turn = turn();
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
        assert_eq!(gate.update(10 * MS, Some(10 * MS), &pinch), None);
        assert!(gate.register(10 * MS, r));
        let lease = Lease::take(Scope::Control, SensorRef::occurrence("p"), None).expect("a lease");
        gate.hold(LeaseToken(1));
        let mut answered = Vec::new();
        for step in 2..5u64 {
            let at = step * 10 * MS;
            answered.extend(gate.update(at, Some(at), &pinch));
        }
        assert!(gate.dragging(), "{answered:?}");
        assert!(matches!(
            answered.as_slice(),
            [PointerGesture::Hover(_), PointerGesture::Begin(_), PointerGesture::Update(_)]
        ));
        let cancelled = gate.revoke();
        assert!(cancelled.drag_cancelled && cancelled.leases_released == 1);
        assert_eq!(gate.drain_released(), vec![LeaseToken(1)]);
        lease.release();
        assert_eq!(gate.update(60 * MS, Some(60 * MS), &pinch), None);
        let last = gate.trace().last().copied().expect("a step");
        assert!(
            step_words(&last, 60 * MS).contains("no current registration and grant"),
            "{}",
            step_words(&last, 60 * MS)
        );
    }

    #[test]
    fn an_expired_reader_releases_control_and_cannot_reach_the_next_grant() {
        let _turn = turn();
        let before = outstanding_in(Scope::Control);
        let sensor = || SensorRef::occurrence("p").with_unit("U");
        let mut path = Path::default();
        let first = Registration::granted_until("p/session-1", "cal-1", 100 * MS);
        path.grant(first, sensor(), 0).unwrap();
        let old = {
            let mut control = path.gate.lock().unwrap();
            let grant = control.grant.as_ref().unwrap();
            let token = grant.token;
            let old = Arc::downgrade(&grant.lease);
            let pinch = [HandObservation { center: [0.5, 0.5], pointer: [0.5, 0.45], pinched: true }];
            for at in [10 * MS, 20 * MS, 30 * MS] {
                assert_eq!(control.authorize(token, true, at), Ok(true));
                control.input.update(at, Some(at), &pinch);
            }
            assert!(control.input.dragging());
            assert_eq!(control.authorize(token, true, 100 * MS - 1), Ok(true));
            assert_eq!(control.authorize(token, true, 100 * MS),
                Err(Cancelled { drag_cancelled: true, leases_released: 1 }));
            assert!(old.upgrade().is_none());
            assert!(!control.input.dragging());
            assert!(control.input.registration().is_none());
            token
        };
        assert_eq!(outstanding_in(Scope::Control), before);

        let next = Registration::granted_until("p/session-2", "cal-2", 250 * MS);
        path.grant(next, sensor(), 120 * MS).unwrap();
        let mut control = path.gate.lock().unwrap();
        let new = control.grant.as_ref().unwrap().token;
        assert_ne!(new, old);
        assert_eq!(control.authorize(old, true, 130 * MS), Ok(false));
        assert_eq!(control.authorize(old, false, 130 * MS), Ok(false));
        assert_eq!(control.authorize(new, true, 130 * MS), Ok(true));
        assert_eq!(control.input.leases(), 1);
        assert_eq!(control.authorize(new, false, 140 * MS),
            Err(Cancelled { drag_cancelled: false, leases_released: 1 }));
        assert_eq!(control.authorize(new, true, 150 * MS), Ok(false));
        assert_eq!(outstanding_in(Scope::Control), before);
    }

    #[test]
    fn a_moved_mount_invalidates_the_surface_mapping_mid_drag() {
        let _turn = turn();
        let before = outstanding_in(Scope::Control);
        let calibration = "U installed from 1 · pose calibration 0a1b2c3d4e5f";
        let mapping = Mapping {
            placement: "p".to_owned(),
            object: ObjectRef::new(
                lince_ailuros_project::ProjectId("Head".to_owned()),
                Vec::new(),
                lince_ailuros_project::objects::Discipline::Assembly,
                ObjectKey::Placement(lince_scene::ids::SlotId::generate()),
            )
            .expect("a placement reference"),
        };
        let sensor = || SensorRef::occurrence("p").with_unit("U");
        let mut path = Path::default();
        assert!(path.mapping().is_none(), "nothing is mapped before a grant");
        let r = registration("p/session-1", calibration, true, 10 * MS).expect("a registration");
        assert_eq!(path.grant(r, sensor(), 10 * MS), Ok(1));
        path.map(mapping.clone());
        let (held, registration_in_place) = path.mapping().expect("the grant is mapped");
        assert_eq!(held, mapping);
        assert_eq!(registration_in_place.calibration, calibration);

        let pinch = [HandObservation {
            center: [0.5, 0.5],
            pointer: [0.5, 0.45],
            pinched: true,
        }];
        {
            let g = &mut path.gate.lock().expect("the gate").input;
            for step in 2..5u64 {
                let at = step * 10 * MS;
                let _ = g.update(at, Some(at), &pinch);
            }
            assert!(g.dragging(), "a drag is in progress");
        }

        let why = "the mount of p moved since the pose was selected".to_owned();
        let cancelled = path.invalidate(why.clone());
        assert!(cancelled.drag_cancelled, "{cancelled:?}");
        assert_eq!(cancelled.leases_released, 1);
        assert_eq!(path.leases(), 0);
        assert_eq!(outstanding_in(Scope::Control), before);
        assert_eq!(path.invalidated(), Some(why.as_str()));
        assert!(path.mapping().is_none(), "no grant stands on the old mapping");
        {
            let g = &mut path.gate.lock().expect("the gate").input;
            assert_eq!(g.update(60 * MS, Some(60 * MS), &pinch), None);
        }

        let fresh = "U installed from 1 · pose calibration 99aa88bb77cc";
        let r = registration("p/session-1", fresh, true, 70 * MS).expect("a fresh registration");
        assert_eq!(path.grant(r, sensor(), 70 * MS), Ok(1));
        path.map(mapping);
        assert_eq!(path.invalidated(), None);
        assert_eq!(
            path.mapping().map(|(_, r)| r.calibration),
            Some(fresh.to_owned())
        );
        path.end(InputGate::revoke);
        assert_eq!(outstanding_in(Scope::Control), before);
    }
}
