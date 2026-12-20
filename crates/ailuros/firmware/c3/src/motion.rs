//! Common, allocation-free paired wheel controller. This module uses only
//! core. A board adapter supplies the local clock and observations. There
//! is deliberately no decoder, port, durable request or motor pin here.
pub const REVISION: &str = "paired-pi/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Workspace,
    Karma,
    Delegate,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Request {
    pub owner: Owner,
    pub sequence: u64,
    pub issued_ns: u64,
    pub until_ns: u64,
    pub forward_m_s: f64,
    pub yaw_rad_s: f64,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub identity: u64,
    pub track_m: f64,
    pub radius_m: [f64; 2],
    pub period_ns: u64,
    pub watchdog_ns: u64,
    pub command_age_ns: u64,
    pub sensor_age_ns: u64,
    pub speed_m_s: f64,
    pub steering_rad_s: f64,
    pub acceleration_m_s2: f64,
    pub current_a: f64,
    pub temperature_k: f64,
    pub workspace_m: [f64; 4],
    pub braking_m: f64,
    pub kp: f64,
    pub ki: f64,
    pub filter: f64,
    pub max_duty: f64,
}
impl Limits {
    pub fn known(&self) -> bool {
        let [x0, y0, x1, y1] = self.workspace_m;
        self.identity != 0
            && self.period_ns > 0
            && self.watchdog_ns >= self.period_ns
            && self.command_age_ns > 0
            && self.sensor_age_ns > 0
            && [
                self.track_m,
                self.radius_m[0],
                self.radius_m[1],
                self.speed_m_s,
                self.steering_rad_s,
                self.acceleration_m_s2,
                self.current_a,
                self.temperature_k,
                self.braking_m,
                self.kp,
                self.filter,
                self.max_duty,
            ]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
            && self.ki.is_finite()
            && self.ki >= 0.
            && self.filter <= 1.
            && self.max_duty <= 1.
            && self.workspace_m.iter().all(|v| v.is_finite())
            && x1 > x0 + 2. * self.braking_m
            && y1 > y0 + 2. * self.braking_m
    }
    pub fn speeds(&self, r: Request) -> [f64; 2] {
        let half = r.yaw_rad_s * self.track_m * 0.5;
        [
            (r.forward_m_s - half) / self.radius_m[0],
            (r.forward_m_s + half) / self.radius_m[1],
        ]
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    pub identity: u64,
    pub captured_ns: u64,
    pub wheel_rad_s: [f64; 2],
    pub current_a: [f64; 2],
    pub temperature_k: [f64; 2],
    pub location_m: [f64; 2],
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Reason {
    Disabled,
    UnknownLimits,
    WrongPod,
    LocalStop,
    Withdrawn,
    LinkLost,
    Watchdog,
    WindowExpired,
    Expired,
    Age,
    Replayed,
    Conflict,
    InvalidRequest,
    Clock,
    MissingSensor,
    StaleSensor,
    OverCurrent,
    OverTemperature,
    Speed,
    Boundary,
    StaleCalibration,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Idle,
    Following,
    Stopping,
    Stopped,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Output {
    pub mode: Mode,
    pub reason: Option<Reason>,
    pub duty: [f64; 2],
    pub goal: [f64; 2],
    pub filtered: [f64; 2],
    pub error: [f64; 2],
    pub saturated: [bool; 2],
    pub command_age_ns: Option<u64>,
    pub observation_age_ns: Option<u64>,
    pub skipped: u64,
}

pub struct Pair {
    settings: Limits,
    enabled: Option<(u64, u64)>,
    request: Option<Request>,
    last_sequence: u64,
    last_ns: Option<u64>,
    last_sample: Option<u64>,
    stopped_at: Option<u64>,
    previous: Output,
    integral: [f64; 2],
    resting: u8,
}
impl Pair {
    pub fn new(settings: Limits) -> Self {
        Self {
            settings,
            enabled: None,
            request: None,
            last_sequence: 0,
            last_ns: None,
            last_sample: None,
            stopped_at: None,
            integral: [0.; 2],
            resting: 0,
            previous: Output {
                mode: Mode::Idle,
                reason: Some(Reason::Disabled),
                duty: [0.; 2],
                goal: [0.; 2],
                filtered: [0.; 2],
                error: [0.; 2],
                saturated: [false; 2],
                command_age_ns: None,
                observation_age_ns: None,
                skipped: 0,
            },
        }
    }
    pub fn enable(&mut self, now: u64, until: u64, identity: u64) -> Result<(), Reason> {
        if !self.settings.known() {
            return Err(Reason::UnknownLimits);
        }
        if self.settings.identity != identity {
            return Err(Reason::WrongPod);
        }
        if now >= until || self.last_ns.is_some_and(|ns| ns > now) {
            return Err(Reason::Clock);
        }
        if self.enabled.is_some() || self.previous.mode == Mode::Stopping {
            return Err(Reason::Conflict);
        }
        self.enabled = Some((now, until));
        self.request = None;
        self.last_sample = None;
        self.stopped_at = None;
        self.last_ns = None;
        self.previous = Self::new(self.settings).previous;
        self.previous.reason = None;
        self.resting = 0;
        self.integral = [0.; 2];
        Ok(())
    }
    pub fn valid_until(&self) -> Option<u64> {
        let (_, end) = self.enabled?;
        let lease = self.request?.until_ns;
        let tick_limit = self.last_ns?.saturating_add(self.settings.watchdog_ns);
        let sensor_limit = self
            .last_sample?
            .saturating_add(self.settings.sensor_age_ns);
        Some(end.min(lease).min(tick_limit).min(sensor_limit))
    }
    pub fn trip(&mut self, now: u64, reason: Reason) -> Output {
        if self.stopped_at.is_none() {
            self.stopped_at = Some(now);
            self.previous.mode = Mode::Stopping;
            self.previous.reason = Some(reason);
        }
        self.enabled = None;
        self.request = None;
        self.previous.duty = [0.; 2];
        self.previous.goal = [0.; 2];
        self.previous.error = [0.; 2];
        self.previous.saturated = [false; 2];
        self.integral = [0.; 2];
        self.previous
    }
    /// Called by the local board at every poll, including when no update
    /// or link message is due. Times are on the local monotonic clock.
    pub fn supervise(&mut self, now: u64) -> Option<Output> {
        let (start, end) = self.enabled?;
        let previous = self.last_ns.unwrap_or(start);
        let reason = if now < previous {
            Reason::Clock
        } else if now >= end {
            Reason::WindowExpired
        } else if self.request.is_some_and(|r| now >= r.until_ns) {
            Reason::Expired
        } else if now - previous > self.settings.watchdog_ns {
            Reason::Watchdog
        } else if self
            .last_sample
            .is_some_and(|at| now.saturating_sub(at) > self.settings.sensor_age_ns)
        {
            Reason::StaleSensor
        } else {
            return None;
        };
        Some(self.trip(now, reason))
    }
    /// The board receives observations asynchronously between ticks.
    /// Enforce sensor limits on receipt and include the actual acquisition
    /// time in the independent deadline without advancing the PI loop.
    pub fn observe(&mut self, now: u64, s: Observation) -> Result<(), Reason> {
        self.inspect(now, s)?;
        self.last_sample = Some(s.captured_ns);
        Ok(())
    }
    fn inspect(&self, now: u64, s: Observation) -> Result<(), Reason> {
        let l = &self.settings;
        if s.identity != l.identity {
            return Err(Reason::WrongPod);
        }
        if s.captured_ns > now
            || now - s.captured_ns > l.sensor_age_ns
            || self.last_sample.is_some_and(|v| v > s.captured_ns)
        {
            return Err(Reason::StaleSensor);
        }
        if !s
            .wheel_rad_s
            .iter()
            .chain(&s.current_a)
            .chain(&s.temperature_k)
            .chain(&s.location_m)
            .all(|n| n.is_finite())
            || s.temperature_k.iter().any(|&k| k <= 0.)
        {
            return Err(Reason::MissingSensor);
        }
        if s.current_a.iter().any(|i| i.abs() > l.current_a) {
            return Err(Reason::OverCurrent);
        }
        if s.temperature_k.iter().any(|&t| t > l.temperature_k) {
            return Err(Reason::OverTemperature);
        }
        if (0..2).any(|i| s.wheel_rad_s[i].abs() * l.radius_m[i] > l.speed_m_s) {
            return Err(Reason::Speed);
        }
        let [x, y] = s.location_m;
        let [x0, y0, x1, y1] = l.workspace_m;
        if x < x0 + l.braking_m
            || x > x1 - l.braking_m
            || y < y0 + l.braking_m
            || y > y1 - l.braking_m
        {
            return Err(Reason::Boundary);
        }
        Ok(())
    }
    fn accept(&mut self, now: u64, r: Request) -> Result<(), Reason> {
        let (start, _) = self.enabled.ok_or(Reason::Disabled)?;
        if self.request.is_some_and(|old| old.owner != r.owner) {
            return Err(Reason::Conflict);
        }
        if r.sequence <= self.last_sequence
            || r.issued_ns < start
            || self.request.is_some_and(|old| r.issued_ns < old.issued_ns)
        {
            return Err(Reason::Replayed);
        }
        if r.issued_ns > now || now - r.issued_ns > self.settings.command_age_ns {
            return Err(Reason::Age);
        }
        if now >= r.until_ns {
            return Err(Reason::Expired);
        }
        let l = self.settings;
        if !r.forward_m_s.is_finite()
            || !r.yaw_rad_s.is_finite()
            || r.forward_m_s.abs() > l.speed_m_s
            || r.yaw_rad_s.abs() > l.steering_rad_s
            || l.speeds(r)
                .iter()
                .zip(l.radius_m)
                .any(|(w, r)| !w.is_finite() || w.abs() * r > l.speed_m_s)
        {
            return Err(Reason::InvalidRequest);
        }
        self.request = Some(r);
        self.last_sequence = r.sequence;
        Ok(())
    }
    pub fn update(
        &mut self,
        now: u64,
        sensor: Option<Observation>,
        incoming: Option<Request>,
    ) -> Output {
        let l = self.settings;
        self.previous.command_age_ns = incoming
            .or(self.request)
            .and_then(|r| now.checked_sub(r.issued_ns));
        self.previous.observation_age_ns = sensor.and_then(|s| now.checked_sub(s.captured_ns));
        if !l.known() {
            return self.trip(now, Reason::UnknownLimits);
        }
        self.previous.skipped = self.last_ns.map_or(0, |t| {
            (now.saturating_sub(t) / l.period_ns).saturating_sub(1)
        });
        if let Some(output) = self.supervise(now) {
            return output;
        }
        if self.enabled.is_none() {
            if self.previous.mode == Mode::Stopping && self.stopped_at.is_some_and(|t| now > t) {
                if sensor.is_some_and(|s| {
                    self.inspect(now, s).is_ok()
                        && s.wheel_rad_s.iter().all(|n| n.abs() < 0.01)
                        && self.last_sample.is_none_or(|t| s.captured_ns > t)
                }) {
                    self.last_sample = sensor.map(|s| s.captured_ns);
                    self.resting = self.resting.saturating_add(1);
                    if self.resting >= 3 {
                        self.previous.mode = Mode::Stopped
                    }
                } else {
                    self.resting = 0;
                }
            }
            return self.previous;
        }
        if self.last_ns.is_some_and(|t| now <= t) {
            return self.trip(now, Reason::Clock);
        }
        let Some(sensor) = sensor else {
            return self.trip(now, Reason::MissingSensor);
        };
        if let Err(reason) = self.inspect(now, sensor) {
            return self.trip(now, reason);
        }
        let step_ns = self.last_ns.map_or(l.period_ns, |t| now - t);
        self.last_ns = Some(now);
        self.last_sample = Some(sensor.captured_ns);
        if let Some(r) = incoming
            && let Err(reason) = self.accept(now, r)
        {
            return self.trip(now, reason);
        }
        let Some(request) = self.request else {
            return self.previous;
        };
        let desired = l.speeds(request);
        let dt = step_ns as f64 * 1e-9;
        self.previous.mode = Mode::Following;
        for i in 0..2 {
            let max = l.acceleration_m_s2 * dt / l.radius_m[i];
            self.previous.goal[i] += (desired[i] - self.previous.goal[i]).clamp(-max, max);
            self.previous.filtered[i] +=
                l.filter * (sensor.wheel_rad_s[i] - self.previous.filtered[i]);
            let error = self.previous.goal[i] - self.previous.filtered[i];
            let increment = l.ki * dt * error;
            let raw = l.kp * error + self.integral[i] + increment;
            if !raw.is_finite() {
                return self.trip(now, Reason::InvalidRequest);
            }
            let bounded = raw.clamp(-l.max_duty, l.max_duty);
            if raw == bounded || (raw - bounded) * increment <= 0. {
                self.integral[i] += increment
            }
            self.previous.error[i] = error;
            self.previous.saturated[i] = bounded != raw;
            self.previous.duty[i] = bounded;
        }
        self.previous
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const MS: u64 = 1_000_000;
    fn policy() -> Limits {
        Limits {
            identity: 73,
            track_m: 0.2,
            radius_m: [0.05; 2],
            period_ns: 10 * MS,
            watchdog_ns: 30 * MS,
            command_age_ns: 50 * MS,
            sensor_age_ns: 20 * MS,
            speed_m_s: 0.25,
            steering_rad_s: 2.,
            acceleration_m_s2: 1.,
            current_a: 2.,
            temperature_k: 320.,
            workspace_m: [-2., -2., 2., 2.],
            braking_m: 0.1,
            kp: 0.5,
            ki: 0.,
            filter: 1.,
            max_duty: 0.7,
        }
    }
    fn reading(ns: u64) -> Observation {
        Observation {
            identity: 73,
            captured_ns: ns,
            wheel_rad_s: [1.; 2],
            current_a: [0.1; 2],
            temperature_k: [300.; 2],
            location_m: [0.; 2],
        }
    }
    fn request(seq: u64, issued: u64) -> Request {
        Request {
            owner: Owner::Workspace,
            sequence: seq,
            issued_ns: issued,
            until_ns: issued + 100 * MS,
            forward_m_s: 0.1,
            yaw_rad_s: 0.,
        }
    }
    #[test]
    fn local_clock_has_no_display_dependency() {
        let mut unit = Pair::new(policy());
        unit.enable(0, 1000 * MS, 73).unwrap();
        let output = unit.update(0, Some(reading(0)), Some(request(1, 0)));
        assert_eq!(output.mode, Mode::Following);
        assert!(unit.supervise(10 * MS).is_none());
        let fault = unit.supervise(31 * MS).unwrap();
        assert_eq!(fault.reason, Some(Reason::Watchdog));
        assert_eq!(fault.duty, [0.; 2]);
        let resumed = unit.update(40 * MS, Some(reading(40 * MS)), Some(request(2, 40 * MS)));
        assert_eq!(resumed.duty, [0.; 2]);
        assert_eq!(resumed.reason, Some(Reason::Watchdog));
    }
    #[test]
    fn two_pod_targets_have_forward_and_left_positive() {
        let mut r = request(1, 0);
        assert_eq!(policy().speeds(r), [2., 2.]);
        r.forward_m_s = 0.;
        r.yaw_rad_s = 1.;
        assert_eq!(policy().speeds(r), [-2., 2.]);
    }
}
