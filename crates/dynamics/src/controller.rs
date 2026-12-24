//! Controlled motion and stopping, as a clocked update (Ailuros 18:
//! `institute/trails/final/ailuros/18-control.lingua`).
//!
//! ```text
//!  a request (Workspace, Karma, a delegated controller) ─┐
//!  an observation (encoder, inertial) ──────────────────┤
//!  the local activation, for one configuration and window ─┐
//!                                                          ▼
//!                               Controller::update(now_ns, sample, request)
//!                                      │  limits, expiry, watchdog, local stop
//!                                      ▼
//!                               Command { joint, value, simulated_only: true }
//!                                      │
//!                                      ╳  no path from here to a physical output
//! ```
//!
//! **This crate commands nothing real.** A [`Command`] is a number this module computed; the
//! device adapter is the only thing that may act, it lives in another crate, and nothing here
//! holds a handle to it. [`Command::simulated_only`] is set by the one constructor that exists
//! and no function in this crate clears it; the struct is `#[non_exhaustive]`, so no caller
//! outside this crate can write a `Command` with it false either. There is no `Physical`
//! variant of [`Destination`].
//!
//! **Enforcement is local.** [`Controller::watchdog`] and [`Controller::stop`] read the
//! controller's own clock, its own activation and its own last admitted sample. They read no
//! Cell, no display, no session: an open Workspace is neither needed nor consulted, and losing
//! one changes nothing about whether motion stops.
//!
//! **An expiry is not a pause.** A request's lease runs up to but excluding `until_ns`. The
//! first update at or after it enters [`State::Stopping`] and withdraws the activation. A
//! request arriving later — a reconnection — is refused with [`Refusal::NotActivated`]: motion
//! resumes only after a fresh local activation, never by reconnecting.
//!
//! Rates are radians a second for a turning joint and metres a second for a sliding one,
//! accelerations the same per second, torques newton-metres, and time is integer nanoseconds.

use lince_av::feed::observation::{Observation, Reading, Usable, Validity, admit};

/// The freshness limit a drive controller takes its observations under, nanoseconds (16's
/// synthetic limit, which 18 inherits).
pub const SAMPLE_LIMIT_NS: u64 = 100_000_000;
/// How old a request may be when it arrives, nanoseconds. A later one is a delayed command.
pub const REQUEST_AGE_LIMIT_NS: u64 = 50_000_000;
/// The control period 18's deterministic check uses, nanoseconds.
pub const PERIOD_NS: u64 = 10_000_000;
/// How many stops and refusals are kept for inspection.
pub const RECORDED: usize = 32;

/// What a configuration is allowed to do. A limit that is not known is not a limit: a controller
/// built without one refuses motion rather than assuming it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The largest joint rate, per second.
    pub max_speed: f64,
    /// The largest change of joint rate, per second squared.
    pub max_accel: f64,
    /// The largest joint torque, newton-metres.
    pub max_torque: f64,
}

impl Limits {
    /// Whether every limit is known and usable. 18: "Reject motion when a required limit or
    /// calibration is unknown."
    pub fn known(&self) -> bool {
        [self.max_speed, self.max_accel, self.max_torque]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.0)
    }
}

impl Default for Limits {
    /// The slow, supervised first trials of 18: 4 rad/s, 20 rad/s², 2 N·m.
    fn default() -> Limits {
        Limits {
            max_speed: 4.0,
            max_accel: 20.0,
            max_torque: 2.0,
        }
    }
}

/// Where a controller's commands go. There is no physical destination in this crate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Destination {
    /// A simulated base. The default, and what a pod exchange returns to.
    #[default]
    Simulated,
    /// A real machine watched but not driven: commands are computed and compared, never applied.
    Monitored,
}

impl Destination {
    pub fn name(self) -> &'static str {
        match self {
            Destination::Simulated => "simulated",
            Destination::Monitored => "monitored",
        }
    }
}

/// Where the controller stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Following { since_ns: u64 },
    Stopping { since_ns: u64 },
    Stopped,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Following { .. } => "following",
            State::Stopping { .. } => "stopping",
            State::Stopped => "stopped",
        }
    }

    /// Whether a request is being followed.
    pub fn following(self) -> bool {
        matches!(self, State::Following { .. })
    }
}

/// Who asked for a move. Each reaches the controller through the same bounded interface, and
/// each is bounded the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Workspace,
    Karma,
    Delegated,
    /// A request read back from a journal or a recording. Always refused: movement is never
    /// replayed onto a machine.
    Replay,
}

/// A bounded move request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub joint: usize,
    /// The commanded joint rate, per second.
    pub value: f64,
    /// When it was issued, on the controller's clock.
    pub issued_ns: u64,
    /// Its lease ends here, **exclusive**: at `until_ns` the request no longer holds.
    pub until_ns: u64,
    pub source: Source,
}

impl Request {
    /// A Workspace request for `joint` at `value`, issued now and leased until `until_ns`.
    pub fn now(joint: usize, value: f64, issued_ns: u64, until_ns: u64) -> Request {
        Request {
            joint,
            value,
            issued_ns,
            until_ns,
            source: Source::Workspace,
        }
    }
}

/// Why a request was not taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// Older on arrival than a controller may accept.
    Late { age_ns: u64, limit_ns: u64 },
    /// Its lease had already ended when it arrived.
    Expired,
    /// No local activation covers this moment and this configuration. What a reconnection after
    /// an expiry gets: resuming needs a fresh activation, not a reconnection.
    NotActivated,
    /// Read back from a journal or a recording.
    Replayed,
    /// A required limit or calibration is unknown.
    UnknownLimit,
    /// Another joint is already being driven by a live request.
    Conflicting { held: usize },
    /// The value is not a finite number.
    NotFinite,
}

impl Refusal {
    /// The reason to show beside the request in the timeline.
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::Late { .. } => "the request arrived later than a controller may accept",
            Refusal::Expired => "the request's lease had already ended",
            Refusal::NotActivated => {
                "no local activation covers this configuration and moment; activate locally again"
            }
            Refusal::Replayed => "movement is never replayed onto a machine",
            Refusal::UnknownLimit => "a required limit or calibration is unknown",
            Refusal::Conflicting { .. } => "another joint is already being driven",
            Refusal::NotFinite => "the commanded value is not a finite number",
        }
    }
}

/// Why motion stopped. Every stop has one, and it is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// The active request's lease ended.
    Expiry,
    /// The independent local stop.
    LocalStop,
    /// The watchdog: nothing fresh enough arrived.
    Watchdog,
    /// A required observation stopped being usable.
    LostSensing,
    /// The operator withdrew the activation.
    OperatorWithdrawal,
    /// A pod was loaded or replaced.
    PodChange,
}

impl StopReason {
    pub fn reason(self) -> &'static str {
        match self {
            StopReason::Expiry => "the request expired",
            StopReason::LocalStop => "the local stop was pressed",
            StopReason::Watchdog => "the watchdog found no fresh input",
            StopReason::LostSensing => "a required observation is no longer usable",
            StopReason::OperatorWithdrawal => "the operator withdrew the activation",
            StopReason::PodChange => "a pod was loaded or replaced",
        }
    }
}

/// One stop, as it happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    pub at_ns: u64,
    pub reason: StopReason,
}

/// A local activation: explicit, for one configuration and one time window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activation {
    /// The configuration it was given for. A pod exchange changes it, and an activation for the
    /// old one does not cover the new one.
    pub configuration: String,
    pub from_ns: u64,
    /// Exclusive.
    pub until_ns: u64,
}

impl Activation {
    /// Whether it covers `now_ns` for `configuration`.
    pub fn covers(&self, now_ns: u64, configuration: &str) -> bool {
        self.configuration == configuration && self.from_ns <= now_ns && now_ns < self.until_ns
    }
}

/// A command this crate computes. It is never a physical output; the device adapter is the only
/// thing that may act, and it is not reachable from here.
///
/// `#[non_exhaustive]`: outside this crate a `Command` can only come from
/// [`Command::simulated`], which sets `simulated_only` true. Inside this crate that constructor
/// is the only place the field is written, and nothing clears it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Command {
    pub joint: usize,
    /// The commanded joint rate, per second, already inside the limits.
    pub value: f64,
    /// Always true.
    pub simulated_only: bool,
}

impl Command {
    /// The only way to make one.
    pub fn simulated(joint: usize, value: f64) -> Command {
        Command {
            joint,
            value,
            simulated_only: true,
        }
    }
}

impl Default for Command {
    fn default() -> Command {
        Command::simulated(0, 0.0)
    }
}

/// A limit's magnitude, or zero when it is not a finite number.
fn finite_or_zero(limit: f64) -> f64 {
    if limit.is_finite() { limit.abs() } else { 0.0 }
}

/// A request the controller holds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    joint: usize,
    value: f64,
    until_ns: u64,
}

/// The clocked update over samples and limits, separate from any board driver and from any
/// physical output. This crate commands nothing real.
#[derive(Clone, Debug)]
pub struct Controller {
    pub limits: Limits,
    /// How long after the last admitted sample the watchdog fires, nanoseconds.
    pub expiry_ns: u64,
    period_ns: u64,
    configuration: String,
    destination: Destination,
    state: State,
    activation: Option<Activation>,
    held: Option<Held>,
    value: f64,
    joint: usize,
    last_sample_ns: Option<u64>,
    last_usable: Usable,
    stops: Vec<Stop>,
    refusals: Vec<(u64, Refusal)>,
    saturated: u64,
    commands: u64,
}

impl Controller {
    /// A controller for `configuration`, idle, with no activation and a simulated destination.
    pub fn new(configuration: &str, limits: Limits) -> Controller {
        Controller {
            limits,
            expiry_ns: SAMPLE_LIMIT_NS,
            period_ns: PERIOD_NS,
            configuration: configuration.into(),
            destination: Destination::Simulated,
            state: State::Idle,
            activation: None,
            held: None,
            value: 0.0,
            joint: 0,
            last_sample_ns: None,
            last_usable: Usable::Yes,
            stops: Vec::new(),
            refusals: Vec::new(),
            saturated: 0,
            commands: 0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn destination(&self) -> Destination {
        self.destination
    }

    pub fn configuration(&self) -> &str {
        &self.configuration
    }

    /// The commanded joint rate as it stands.
    pub fn value(&self) -> f64 {
        self.value
    }

    /// The control period, nanoseconds.
    pub fn period_ns(&self) -> u64 {
        self.period_ns
    }

    /// Sets the control period. Zero is refused.
    pub fn set_period_ns(&mut self, period_ns: u64) {
        if period_ns > 0 {
            self.period_ns = period_ns;
        }
    }

    /// Every stop so far, newest last.
    pub fn stops(&self) -> &[Stop] {
        &self.stops
    }

    /// Every refused request so far, newest last.
    pub fn refusals(&self) -> &[(u64, Refusal)] {
        &self.refusals
    }

    /// The last refusal, if a request was refused.
    pub fn last_refusal(&self) -> Option<Refusal> {
        self.refusals.last().map(|(_, r)| *r)
    }

    /// How the last sample offered stood.
    pub fn last_usable(&self) -> &Usable {
        &self.last_usable
    }

    /// How many commands hit a limit.
    pub fn saturated(&self) -> u64 {
        self.saturated
    }

    /// How many commands were computed.
    pub fn commands(&self) -> u64 {
        self.commands
    }

    /// Whether an activation covers `now_ns` for this configuration.
    pub fn activated(&self, now_ns: u64) -> bool {
        self.activation
            .as_ref()
            .is_some_and(|a| a.covers(now_ns, &self.configuration))
    }

    /// The explicit local activation 18 requires: one configuration, one time window. Refused
    /// when a limit is unknown, so motion cannot be enabled on an unknown configuration.
    pub fn activate(&mut self, now_ns: u64, until_ns: u64, configuration: &str) -> bool {
        if !self.limits.known() || until_ns <= now_ns || configuration != self.configuration {
            return false;
        }
        self.activation = Some(Activation {
            configuration: configuration.into(),
            from_ns: now_ns,
            until_ns,
        });
        if self.state == State::Stopped {
            self.state = State::Idle;
        }
        true
    }

    /// The operator withdrawing the activation. The active request ends with it.
    pub fn withdraw(&mut self, now_ns: u64) {
        self.activation = None;
        self.begin_stop(now_ns, StopReason::OperatorWithdrawal);
    }

    /// The independent local stop. It needs no Workspace, no display and no request: pressing it
    /// puts the controller into [`State::Stopping`] and withdraws the activation, so nothing
    /// resumes without a fresh one.
    pub fn stop(&mut self, now_ns: u64) {
        self.activation = None;
        self.begin_stop(now_ns, StopReason::LocalStop);
    }

    /// Default to simulation after loading or replacing a pod (18's first bullet).
    ///
    /// The destination becomes [`Destination::Simulated`], the activation and the held request
    /// go, and the controller is idle at rest: a fresh local activation is required before
    /// anything is followed again, because the configuration it was activated for is no longer
    /// the one in front of it.
    pub fn after_pod_change(&mut self) {
        self.destination = Destination::Simulated;
        self.activation = None;
        self.held = None;
        self.value = 0.0;
        self.state = State::Idle;
        self.record_stop(Stop {
            at_ns: 0,
            reason: StopReason::PodChange,
        });
    }

    /// Watches the same machine without driving it. Still no physical output: a monitored run
    /// computes the same commands and compares them, it does not apply them.
    pub fn monitor(&mut self) {
        self.destination = Destination::Monitored;
    }

    /// The watchdog, enforced here and not by an open Workspace.
    ///
    /// True when motion must stop: no local activation covers this moment, the held request's
    /// lease has ended, or nothing usable has arrived within [`Controller::expiry_ns`]. Nothing
    /// in it reads a Cell, a display or a session.
    pub fn watchdog(&self, now_ns: u64) -> bool {
        if !self.activated(now_ns) {
            return true;
        }
        if self.held.is_some_and(|held| now_ns >= held.until_ns) {
            return true;
        }
        match self.last_sample_ns {
            None => self.state.following(),
            Some(at) => now_ns.saturating_sub(at) > self.expiry_ns,
        }
    }

    /// One clocked update.
    ///
    /// In order: the sample is admitted or withheld; an expired lease stops motion and withdraws
    /// the activation; a new request is taken or refused; the watchdog is enforced; and the
    /// commanded value moves toward its target inside the limits.
    pub fn update(
        &mut self,
        now_ns: u64,
        sample: Option<Observation<Reading>>,
        request: Option<Request>,
    ) -> Command {
        if let Some(sample) = sample.as_ref() {
            let window = Validity {
                from_ns: sample.captured.earliest_ns(),
                to_ns: now_ns.saturating_add(self.expiry_ns),
            };
            let verdict = admit(&sample.captured, now_ns, &window, SAMPLE_LIMIT_NS);
            if verdict.admitted() {
                self.last_sample_ns = Some(now_ns);
            } else if self.state.following() {
                self.begin_stop(now_ns, StopReason::LostSensing);
            }
            self.last_usable = verdict;
        }
        // An expired lease stops motion and withdraws the activation, so a request arriving
        // afterwards is refused rather than resumed.
        if self.held.is_some_and(|held| now_ns >= held.until_ns) {
            self.held = None;
            self.activation = None;
            self.begin_stop(now_ns, StopReason::Expiry);
        }
        if let Some(request) = request {
            match self.consider(now_ns, request) {
                Ok(held) => {
                    self.joint = held.joint;
                    self.held = Some(held);
                    if !self.state.following() {
                        self.state = State::Following { since_ns: now_ns };
                    }
                }
                Err(refusal) => self.refuse(now_ns, refusal),
            }
        }
        if self.watchdog(now_ns) && self.state.following() {
            self.begin_stop(now_ns, StopReason::Watchdog);
        }
        // A limit that is not a finite number is not a limit: it bounds everything to nothing,
        // so an unknown speed holds the command at zero and an unknown acceleration lets it
        // change by nothing.
        let max_speed = finite_or_zero(self.limits.max_speed);
        let target = match (self.state, self.held) {
            (State::Following { .. }, Some(held)) => held.value.clamp(-max_speed, max_speed),
            _ => 0.0,
        };
        if self
            .held
            .is_some_and(|held| held.value.abs() > max_speed)
        {
            self.saturated = self.saturated.saturating_add(1);
        }
        let step = finite_or_zero(self.limits.max_accel) * (self.period_ns as f64 / 1e9);
        let delta = (target - self.value).clamp(-step, step);
        self.value += delta;
        if self.value.abs() < 1e-12 {
            self.value = 0.0;
        }
        if matches!(self.state, State::Stopping { .. }) && self.value == 0.0 {
            self.state = State::Stopped;
        }
        self.commands = self.commands.saturating_add(1);
        Command::simulated(self.joint, self.value)
    }

    fn consider(&self, now_ns: u64, request: Request) -> Result<Held, Refusal> {
        if request.source == Source::Replay {
            return Err(Refusal::Replayed);
        }
        if !self.limits.known() {
            return Err(Refusal::UnknownLimit);
        }
        if !request.value.is_finite() {
            return Err(Refusal::NotFinite);
        }
        if !self.activated(now_ns) {
            return Err(Refusal::NotActivated);
        }
        let age_ns = now_ns.saturating_sub(request.issued_ns);
        if age_ns > REQUEST_AGE_LIMIT_NS {
            return Err(Refusal::Late {
                age_ns,
                limit_ns: REQUEST_AGE_LIMIT_NS,
            });
        }
        if request.until_ns <= now_ns {
            return Err(Refusal::Expired);
        }
        if let Some(held) = self.held
            && held.joint != request.joint
        {
            return Err(Refusal::Conflicting { held: held.joint });
        }
        Ok(Held {
            joint: request.joint,
            value: request.value,
            until_ns: request.until_ns,
        })
    }

    fn begin_stop(&mut self, now_ns: u64, reason: StopReason) {
        self.held = None;
        if !matches!(self.state, State::Stopping { .. } | State::Stopped) {
            self.state = State::Stopping { since_ns: now_ns };
        }
        self.record_stop(Stop {
            at_ns: now_ns,
            reason,
        });
    }

    fn record_stop(&mut self, stop: Stop) {
        if self.stops.last() != Some(&stop) {
            self.stops.push(stop);
        }
        while self.stops.len() > RECORDED {
            self.stops.remove(0);
        }
    }

    fn refuse(&mut self, now_ns: u64, refusal: Refusal) {
        self.refusals.push((now_ns, refusal));
        while self.refusals.len() > RECORDED {
            self.refusals.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_av::feed::observation::{Capture, Origin, SensorRef};

    const MS: u64 = 1_000_000;

    fn encoder(now_ns: u64, sequence: u64) -> Observation<Reading> {
        Observation {
            sensor: SensorRef::occurrence("left pod encoder").with_unit("pod-a"),
            installation: "base".into(),
            calibration: "revision 1".into(),
            sequence,
            captured: Capture::local(now_ns.saturating_sub(5 * MS), MS),
            validity: Validity::spanning(now_ns.saturating_sub(6 * MS), 200 * MS),
            origin: Origin::Live,
            value: Reading::Inertial([0.0; 6]),
        }
    }

    fn activated() -> Controller {
        let mut c = Controller::new("two pods, 50 mm wheels", Limits::default());
        assert!(c.activate(0, 10_000 * MS, "two pods, 50 mm wheels"));
        c
    }

    /// 18: a lease from 0 up to but excluding 100 ms, a 10 ms period, no renewal. The first
    /// update at 100 ms enters the stopping state, and reconnecting at 110 ms cannot restart it.
    #[test]
    fn an_expired_request_stops_at_a_hundred_milliseconds_and_does_not_resume() {
        let mut c = activated();
        c.update(0, Some(encoder(0, 1)), Some(Request::now(0, 2.0, 0, 100 * MS)));
        assert!(c.state().following());
        for step in 1..10u64 {
            let at = step * 10 * MS;
            c.update(at, Some(encoder(at, step + 1)), None);
            assert!(c.state().following(), "still following at {at} ns");
        }
        c.update(100 * MS, Some(encoder(100 * MS, 11)), None);
        assert_eq!(c.state(), State::Stopping { since_ns: 100 * MS });
        let command = c.update(
            110 * MS,
            Some(encoder(110 * MS, 12)),
            Some(Request::now(0, 2.0, 110 * MS, 300 * MS)),
        );
        assert!(!c.state().following(), "a reconnection cannot restart it");
        assert_eq!(c.last_refusal(), Some(Refusal::NotActivated));
        assert!(command.simulated_only);
    }

    #[test]
    fn every_command_is_simulated_only_and_a_replayed_request_is_refused() {
        let mut c = activated();
        let replayed = Request {
            source: Source::Replay,
            ..Request::now(0, 2.0, 0, 100 * MS)
        };
        let command = c.update(0, Some(encoder(0, 1)), Some(replayed));
        assert_eq!(c.last_refusal(), Some(Refusal::Replayed));
        assert!(command.simulated_only && command.value == 0.0);
        assert_eq!(c.destination(), Destination::Simulated);
    }

    #[test]
    fn a_pod_change_returns_to_simulation_and_needs_a_fresh_activation() {
        let mut c = activated();
        c.update(0, Some(encoder(0, 1)), Some(Request::now(0, 2.0, 0, 500 * MS)));
        assert!(c.state().following());
        c.after_pod_change();
        assert_eq!(c.state(), State::Idle);
        assert_eq!(c.destination(), Destination::Simulated);
        c.update(
            10 * MS,
            Some(encoder(10 * MS, 2)),
            Some(Request::now(0, 2.0, 10 * MS, 500 * MS)),
        );
        assert_eq!(c.last_refusal(), Some(Refusal::NotActivated));
    }
}
