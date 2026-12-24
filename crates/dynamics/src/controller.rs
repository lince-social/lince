use lince_av::feed::observation::{Observation, Reading, Usable, Validity, admit};

pub const SAMPLE_LIMIT_NS: u64 = 100_000_000;
pub const REQUEST_AGE_LIMIT_NS: u64 = 50_000_000;
pub const PERIOD_NS: u64 = 10_000_000;
pub const RECORDED: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub max_speed: f64,
    pub max_accel: f64,
    pub max_torque: f64,
}

impl Limits {
    pub fn known(&self) -> bool {
        [self.max_speed, self.max_accel, self.max_torque]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.0)
    }
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_speed: 4.0,
            max_accel: 20.0,
            max_torque: 2.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Destination {
    #[default]
    Simulated,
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

    pub fn following(self) -> bool {
        matches!(self, State::Following { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Workspace,
    Karma,
    Delegated,
    Replay,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub joint: usize,
    pub value: f64,
    pub issued_ns: u64,
    pub until_ns: u64,
    pub source: Source,
}

impl Request {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    Late { age_ns: u64, limit_ns: u64 },
    Expired,
    NotActivated,
    Replayed,
    UnknownLimit,
    Conflicting { held: usize },
    NotFinite,
}

impl Refusal {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Expiry,
    LocalStop,
    Watchdog,
    LostSensing,
    OperatorWithdrawal,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    pub at_ns: u64,
    pub reason: StopReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activation {
    pub configuration: String,
    pub from_ns: u64,
    pub until_ns: u64,
}

impl Activation {
    pub fn covers(&self, now_ns: u64, configuration: &str) -> bool {
        self.configuration == configuration && self.from_ns <= now_ns && now_ns < self.until_ns
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Command {
    pub joint: usize,
    pub value: f64,
    pub simulated_only: bool,
}

impl Command {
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

fn finite_or_zero(limit: f64) -> f64 {
    if limit.is_finite() { limit.abs() } else { 0.0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    joint: usize,
    value: f64,
    until_ns: u64,
}

#[derive(Clone, Debug)]
pub struct Controller {
    pub limits: Limits,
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

    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn period_ns(&self) -> u64 {
        self.period_ns
    }

    pub fn set_period_ns(&mut self, period_ns: u64) {
        if period_ns > 0 {
            self.period_ns = period_ns;
        }
    }

    pub fn stops(&self) -> &[Stop] {
        &self.stops
    }

    pub fn refusals(&self) -> &[(u64, Refusal)] {
        &self.refusals
    }

    pub fn last_refusal(&self) -> Option<Refusal> {
        self.refusals.last().map(|(_, r)| *r)
    }

    pub fn last_usable(&self) -> &Usable {
        &self.last_usable
    }

    pub fn saturated(&self) -> u64 {
        self.saturated
    }

    pub fn commands(&self) -> u64 {
        self.commands
    }

    pub fn activated(&self, now_ns: u64) -> bool {
        self.activation
            .as_ref()
            .is_some_and(|a| a.covers(now_ns, &self.configuration))
    }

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

    pub fn withdraw(&mut self, now_ns: u64) {
        self.activation = None;
        self.begin_stop(now_ns, StopReason::OperatorWithdrawal);
    }

    pub fn stop(&mut self, now_ns: u64) {
        self.activation = None;
        self.begin_stop(now_ns, StopReason::LocalStop);
    }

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

    pub fn monitor(&mut self) {
        self.destination = Destination::Monitored;
    }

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
