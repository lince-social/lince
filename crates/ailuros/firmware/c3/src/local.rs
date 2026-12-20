//! Independent local supervisor for two serial smart pods. Control frames
//! are confined to one directly attached operator link. Pod telemetry is
//! accepted only on the separate sensor bus. All deadlines use board time.
//! The enable contact and normally closed stop chain must also gate bridge
//! power independently. A drive command has a finite validity interval.
use crate::motion::{Limits, Mode, Observation, Owner, Pair, Reason, Request};

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub limits: Limits,
    pub pods: [u64; 2],
    /// Signed counts per wheel radian including gearbox and wiring direction.
    pub scales: [f64; 2],
    pub activation_ns: u64,
}
impl Config {
    pub fn valid(&self) -> bool {
        self.limits.known()
            && self.pods[0] != self.pods[1]
            && !self.pods.contains(&0)
            && self.scales.iter().all(|x| x.is_finite() && x.abs() > 0.)
            && self.limits.period_ns >= 10_000_000
            && self.limits.period_ns <= 100_000_000
            && (self.limits.period_ns..=500_000_000).contains(&self.limits.watchdog_ns)
            && self.limits.period_ns <= self.limits.sensor_age_ns
            && (self.limits.period_ns..=60_000_000_000).contains(&self.activation_ns)
    }
}
pub const BAUD: u32 = 460800;
pub const BYTES: usize = 104;
pub type Frame = [u8; BYTES];
pub const STATUS: u8 = 1;
pub const ARM: u8 = 2;
pub const MOVE: u8 = 3;
pub const WITHDRAW: u8 = 4;
pub const HEARTBEAT: u8 = 5;
pub const REPORT: u8 = 6;
pub const SAMPLE: u8 = 7;
pub const BRIDGE: u8 = 8;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Packet {
    pub kind: u8,
    pub words: [u64; 12],
}
impl Packet {
    pub fn new(kind: u8) -> Self {
        Self {
            kind,
            words: [0; 12],
        }
    }
    pub fn frame(self) -> Frame {
        let mut frame = [0; BYTES];
        frame[..4].copy_from_slice(b"PM01");
        frame[4] = self.kind;
        for (v, bytes) in self
            .words
            .into_iter()
            .zip(frame[6..102].chunks_exact_mut(8))
        {
            bytes.copy_from_slice(&v.to_le_bytes())
        }
        let mut crc = 0xffffu16;
        for &b in &frame[..102] {
            crc ^= u16::from(b) << 8;
            for _ in 0..8 {
                crc = if crc & 0x8000 == 0 {
                    crc << 1
                } else {
                    (crc << 1) ^ 0x1021
                }
            }
        }
        frame[102..].copy_from_slice(&crc.to_le_bytes());
        frame
    }
}
pub struct Decoder {
    frame: Frame,
    index: usize,
}
impl Decoder {
    pub const fn new() -> Self {
        Self {
            frame: [0; BYTES],
            index: 0,
        }
    }
    pub fn push(&mut self, byte: u8) -> Option<Packet> {
        self.frame[self.index] = byte;
        self.index += 1;
        if self.index < 4 {
            return None;
        }
        if &self.frame[..4] != b"PM01" {
            self.frame.copy_within(1..self.index, 0);
            self.index -= 1;
            return None;
        }
        if self.index < BYTES {
            return None;
        }
        let mut p = Packet::new(self.frame[4]);
        for (slot, v) in p.words.iter_mut().zip(self.frame[6..102].chunks_exact(8)) {
            *slot = u64::from_le_bytes(v.try_into().ok()?);
        }
        self.index = 0;
        (p.frame() == self.frame).then_some(p)
    }
}
pub fn reasons(v: u64) -> Option<Reason> {
    use Reason::*;
    [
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
    ]
    .into_iter()
    .find(|&r| v == r as u64 + 1)
}
pub fn owner(code: u64) -> Option<Owner> {
    match code {
        1 => Some(Owner::Workspace),
        2 => Some(Owner::Karma),
        3 => Some(Owner::Delegate),
        _ => None,
    }
}
#[derive(Clone, Copy)]
pub struct Contact {
    pub enable: bool,
    pub stop: bool,
}

struct Window {
    until: u64,
    owner: Owner,
    granted: bool,
    last_link: u64,
    last_issued: u64,
    seq: u64,
}
pub struct Local {
    config: Config,
    pair: Pair,
    epoch: u64,
    last_enable: bool,
    window: Option<Window>,
    last_sample: Option<Observation>,
    sent_at: Option<u64>,
    pending: Option<Request>,
    mode: Mode,
    reason: Option<Reason>,
    duty: [f64; 2],
    next_ns: u64,
    last_poll: u64,
    rest_since: Option<u64>,
    rest_samples: u8,
}
impl Local {
    pub fn new(config: Config, nonce: u64) -> Option<Self> {
        if nonce == 0 || !config.valid() {
            return None;
        }
        Some(Self {
            pair: Pair::new(config.limits),
            config,
            epoch: nonce,
            last_enable: true,
            window: None,
            last_sample: None,
            sent_at: None,
            pending: None,
            mode: Mode::Idle,
            reason: Some(Reason::Disabled),
            duty: [0.; 2],
            next_ns: 0,
            last_poll: 0,
            rest_since: None,
            rest_samples: 0,
        })
    }
    pub fn gate(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.granted)
            && self.reason.is_none()
            && self.mode == Mode::Following
    }
    pub fn due(&self, now: u64) -> bool {
        now >= self.next_ns
    }
    pub fn stop(&mut self, now: u64, reason: Reason) {
        // Preserve the first cause of a stop through a trailing in-flight
        // heartbeat, disconnect, late request or withdrawal. The next
        // valid ARM begins a new stop record, still without permission.
        if self.window.is_none() && self.reason.is_some_and(|r| r != Reason::Disabled) {
            return;
        }
        if self.window.take().is_some() {
            self.epoch = self.epoch.wrapping_add(1).max(1);
            self.rest_since = None;
        }
        self.pending = None;
        self.pair.trip(now, reason);
        self.reason = Some(reason);
        self.mode = Mode::Stopping;
        self.duty = [0.; 2];
    }
    /// Levels come from pins on every pass, regardless of the presence
    /// of a packet. A held enable through reset cannot grant a window.
    pub fn poll(&mut self, now: u64, pins: Contact) {
        let pressed = pins.enable && !self.last_enable;
        self.last_enable = pins.enable;
        if now < self.last_poll {
            return self.stop(now, Reason::Clock);
        }
        self.last_poll = now;
        if pins.stop {
            return self.stop(now, Reason::LocalStop);
        }
        let Some(w) = self.window.as_ref() else {
            return;
        };
        let limits = self.config.limits;
        if now >= w.until {
            return self.stop(now, Reason::WindowExpired);
        }
        if now.saturating_sub(w.last_link) > limits.watchdog_ns {
            return self.stop(now, Reason::LinkLost);
        }
        if w.granted && !pins.enable {
            return self.stop(now, Reason::Withdrawn);
        }
        if !w.granted && pressed {
            if !self.stationary(now) {
                return self.stop(now, Reason::MissingSensor);
            }
            self.pair = Pair::new(limits);
            if let Err(r) = self.pair.enable(now, w.until, limits.identity) {
                return self.stop(now, r);
            }
            if let Some(w) = self.window.as_mut() {
                w.granted = true
            }
            self.reason = None;
            self.mode = Mode::Idle;
        }
        if let Some(output) = self.pair.supervise(now) {
            self.stop(now, output.reason.unwrap_or(Reason::Watchdog));
        }
    }
    fn stationary(&self, now: u64) -> bool {
        let l = self.config.limits;
        // Elapsed wall time alone cannot establish standstill. Require
        // three distinct feedback points spanning two control periods.
        let Some((start, last)) = self.rest_since.zip(self.last_sample) else {
            return false;
        };
        self.rest_samples >= 3
            && last.captured_ns.saturating_sub(start) >= 2 * l.period_ns
            && last.captured_ns <= now
            && now - last.captured_ns <= l.sensor_age_ns
    }
    /// A request refers to this boot/window generation, this immutable
    /// profile, a board-clock timestamp and a strictly increasing serial.
    pub fn operator(&mut self, now: u64, packet: Packet, pins: Contact) -> Packet {
        self.poll(now, pins);
        let [
            id,
            epoch,
            seq,
            issued,
            until,
            source,
            speed,
            yaw,
            _,
            _,
            _,
            _,
        ] = packet.words;
        let limits = self.config.limits;
        let why = if packet.kind == STATUS {
            None
        } else if packet.kind == WITHDRAW {
            Some(Reason::Withdrawn)
        } else if pins.stop {
            Some(Reason::LocalStop)
        } else if id != limits.identity {
            Some(Reason::WrongPod)
        } else if epoch != self.epoch || seq == 0 {
            Some(Reason::Replayed)
        } else if issued > now || now - issued > limits.command_age_ns {
            Some(Reason::Age)
        } else if let Some(from) = owner(source) {
            if packet.kind == ARM {
                if self.window.is_some() || pins.enable {
                    Some(Reason::Conflict)
                } else if until <= now || until - issued > self.config.activation_ns {
                    Some(Reason::WindowExpired)
                } else if !self.stationary(now) {
                    Some(Reason::MissingSensor)
                } else {
                    self.window = Some(Window {
                        until,
                        owner: from,
                        granted: false,
                        last_link: now,
                        last_issued: issued,
                        seq,
                    });
                    self.pending = None;
                    self.reason = Some(Reason::Disabled);
                    self.mode = Mode::Idle;
                    None
                }
            } else if let Some(w) = self.window.as_mut() {
                if w.owner != from {
                    Some(Reason::Conflict)
                } else if seq <= w.seq || issued < w.last_issued {
                    Some(Reason::Replayed)
                } else if packet.kind == HEARTBEAT {
                    w.last_link = now;
                    w.last_issued = issued;
                    w.seq = seq;
                    None
                } else if packet.kind != MOVE || !w.granted {
                    Some(Reason::Disabled)
                } else if until > w.until || until <= now {
                    Some(Reason::Expired)
                } else if self.pending.is_some() {
                    Some(Reason::Conflict)
                } else {
                    w.last_link = now;
                    w.seq = seq;
                    w.last_issued = issued;
                    self.pending = Some(Request {
                        owner: from,
                        sequence: seq,
                        issued_ns: issued,
                        until_ns: until,
                        forward_m_s: f64::from_bits(speed),
                        yaw_rad_s: f64::from_bits(yaw),
                    });
                    None
                }
            } else {
                Some(Reason::Disabled)
            }
        } else {
            Some(Reason::InvalidRequest)
        };
        if let Some(r) = why {
            self.stop(now, r)
        }
        self.report(now, seq)
    }
    fn report(&self, now: u64, seq: u64) -> Packet {
        let token = self.window.as_ref();
        let mut p = Packet::new(REPORT);
        let speeds = self
            .last_sample
            .map_or([0; 2], |v| v.wheel_rad_s.map(f64::to_bits));
        p.words = [
            self.config.limits.identity,
            self.epoch,
            seq,
            now,
            token.map_or(0, |w| w.until),
            if token.is_some_and(|w| w.granted) {
                2
            } else if token.is_some() {
                1
            } else {
                0
            },
            self.mode as u64,
            self.reason.map_or(0, |r| r as u64 + 1),
            speeds[0],
            speeds[1],
            self.last_sample.map_or(u64::MAX, |s| s.captured_ns),
            u64::from(self.gate()),
        ];
        p
    }
    /// Telemetry echoes the preceding poll's timestamp on the pod bus.
    /// It carries encoder rates in signed counts/s, currents in A, K and
    /// an independently measured workspace position in m.
    pub fn telemetry(&mut self, now: u64, p: Packet) {
        let [left, right, at, w0, w1, a0, a1, k0, k1, x, y, id] = p.words;
        let l = self.config.limits;
        if p.kind != SAMPLE || [left, right] != self.config.pods || id != l.identity {
            self.last_sample = None;
            self.rest_since = None;
            return self.stop(now, Reason::WrongPod);
        }
        if self.sent_at != Some(at) || at > now || now - at > l.sensor_age_ns
            || self.last_sample.is_some_and(|v| at <= v.captured_ns)
        {
            self.last_sample = None;
            self.rest_since = None;
            return self.stop(now, Reason::StaleSensor);
        }
        self.sent_at = None;
        let velocity = [0, 1].map(|i| f64::from_bits([w0, w1][i]) / self.config.scales[i]);
        let sample = Observation {
            identity: id,
            captured_ns: at,
            wheel_rad_s: velocity,
            current_a: [a0, a1].map(f64::from_bits),
            temperature_k: [k0, k1].map(f64::from_bits),
            location_m: [x, y].map(f64::from_bits),
        };
        if let Err(reason) = self.pair.observe(now, sample) {
            self.last_sample = None;
            self.rest_since = None;
            return self.stop(now, reason);
        }
        if self
            .last_sample
            .is_none_or(|old| at.saturating_sub(old.captured_ns) > l.sensor_age_ns)
        {
            self.rest_since = None;
        }
        self.last_sample = Some(sample);
        if velocity.iter().all(|v| v.abs() <= 0.01) {
            self.rest_samples = if self.rest_since.is_none() {
                1
            } else {
                self.rest_samples.saturating_add(1)
            };
            self.rest_since.get_or_insert(at);
        } else {
            self.rest_since = None;
        }
    }
    /// Each poll includes a hardware-facing validity deadline. Expired
    /// output is zero independently of the host's next packet.
    pub fn step(&mut self, now: u64, pins: Contact) -> Packet {
        self.poll(now, pins);
        let l = self.config.limits;
        if self.due(now) {
            self.next_ns = now.saturating_add(l.period_ns);
            if self.window.as_ref().is_some_and(|w| w.granted) {
                let step = self.pair.update(now, self.last_sample, self.pending.take());
                if let Some(r) = step.reason {
                    self.stop(now, r)
                } else {
                    self.mode = step.mode;
                    self.duty = step.duty;
                }
            } else if self.mode == Mode::Stopping && self.stationary(now) {
                self.mode = Mode::Stopped;
            }
        }
        let mut packet = Packet::new(BRIDGE);
        self.sent_at = Some(now);
        let mut until = now;
        if let Some(w) = &self.window
            && self.gate()
        {
            until = self
                .pair
                .valid_until()
                .unwrap_or(now)
                .min(w.until)
                .min(w.last_link.saturating_add(l.watchdog_ns));
        }
        if self.gate() && until <= now {
            self.stop(now, Reason::Expired)
        }
        let duty = if self.gate() {
            [0, 1].map(|i| {
                if self.config.scales[i] < 0. {
                    -self.duty[i]
                } else {
                    self.duty[i]
                }
            })
        } else {
            [0.; 2]
        };
        packet.words = [
            l.identity,
            self.config.pods[0],
            self.config.pods[1],
            now,
            until,
            duty[0].to_bits(),
            duty[1].to_bits(),
            self.epoch,
            0,
            0,
            0,
            0,
        ];
        packet
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const MS: u64 = 1_000_000;
    const HELD: Contact = Contact {
        enable: true,
        stop: false,
    };
    const FREE: Contact = Contact {
        enable: false,
        stop: false,
    };
    fn config() -> Config {
        Config {
            limits: Limits {
                identity: 42,
                track_m: 0.2,
                radius_m: [0.05; 2],
                period_ns: 10 * MS,
                watchdog_ns: 50 * MS,
                sensor_age_ns: 25 * MS,
                command_age_ns: 30 * MS,
                speed_m_s: 0.3,
                steering_rad_s: 1.5,
                acceleration_m_s2: 1.,
                current_a: 2.,
                temperature_k: 330.,
                workspace_m: [-2., -2., 2., 2.],
                braking_m: 0.1,
                kp: 0.2,
                ki: 0.5,
                filter: 1.,
                max_duty: 0.7,
            },
            scales: [100., -100.],
            pods: [1, 2],
            activation_ns: 1000 * MS,
        }
    }
    fn message(kind: u8, seq: u64, at: u64) -> Packet {
        let mut p = Packet::new(kind);
        p.words = [
            42,
            789,
            seq,
            at,
            500 * MS,
            1,
            0.1f64.to_bits(),
            0,
            0,
            0,
            0,
            0,
        ];
        p
    }
    fn sample(t: u64) -> Packet {
        let mut p = Packet::new(SAMPLE);
        p.words = [
            1,
            2,
            t,
            0,
            0,
            0,
            0,
            300f64.to_bits(),
            300f64.to_bits(),
            0,
            0,
            42,
        ];
        p
    }
    fn idle() -> Local {
        idle_with(config())
    }
    fn idle_with(profile: Config) -> Local {
        let mut board = Local::new(profile, 789).unwrap();
        for i in 0..3 {
            let now = i * 10 * MS;
            board.step(now, FREE);
            board.telemetry(now + MS, sample(now));
        }
        board
    }
    fn moving() -> Local {
        moving_with(config())
    }
    fn moving_with(profile: Config) -> Local {
        let mut board = idle_with(profile);
        let reply = board.operator(22 * MS, message(ARM, 1, 22 * MS), FREE);
        assert_eq!(reply.words[5], 1);
        assert!(!board.gate());
        board.poll(23 * MS, HELD);
        board.operator(24 * MS, message(MOVE, 2, 24 * MS), HELD);
        let duty = board.step(30 * MS, HELD);
        assert!(board.gate());
        assert!(f64::from_bits(duty.words[5]) > 0.);
        assert!(f64::from_bits(duty.words[6]) < 0.);
        assert_eq!(
            duty.words[4],
            (20 * MS + profile.limits.sensor_age_ns).min(24 * MS + profile.limits.watchdog_ns)
        );
        board
    }
    #[test]
    fn rejects_late_replay_and_conflict_and_never_resumes_after_recovery() {
        for (why, kind) in [
            (Reason::Age, 0),
            (Reason::Replayed, 1),
            (Reason::Conflict, 2),
            (Reason::WrongPod, 3),
            (Reason::Withdrawn, 4),
            (Reason::OverCurrent, 5),
        ] {
            let mut board = moving();
            let mut command = message(MOVE, 3, 31 * MS);
            let mut feedback = sample(30 * MS);
            match kind {
                0 => command.words[3] = 0,
                1 => command.words[2] = 2,
                2 => command.words[5] = 2,
                3 => feedback.words[0] = 18,
                4 => command.kind = WITHDRAW,
                5 => feedback.words[5] = 2.1f64.to_bits(),
                _ => unreachable!(),
            }
            if kind == 3 || kind == 5 {
                board.telemetry(31 * MS, feedback)
            } else {
                board.operator(31 * MS, command, HELD);
            }
            assert!(!board.gate());
            for time in [40, 50, 60, 70, 80] {
                let now = time * MS;
                let status = board.operator(now, message(HEARTBEAT, time, now), HELD);
                assert_eq!(reasons(status.words[7]), Some(why));
                assert_eq!(status.words[5], 0);
                let out = board.step(now, HELD);
                assert_eq!(&out.words[5..7], &[0, 0]);
                board.telemetry(now + MS, sample(now));
            }
            assert_eq!(board.mode, Mode::Stopped);
            assert!(!board.gate());
        }
    }
    #[test]
    fn local_lease_link_and_control_watchdog_trip_without_a_host() {
        let mut board = moving();
        for time in [30, 40, 50, 60, 70] {
            if time > 30 {
                board.step(time * MS, HELD);
            }
            board.telemetry((time + 1) * MS, sample(time * MS));
        }
        board.poll(75 * MS, HELD);
        assert_eq!(board.reason, Some(Reason::LinkLost));
        assert!(!board.gate());
        // Even with a live link and usable feedback, missing controller
        // updates disable the gate on the local clock.
        let mut cfg = config();
        cfg.limits.sensor_age_ns = 100 * MS;
        let mut board = moving_with(cfg);
        board.operator(55 * MS, message(HEARTBEAT, 3, 54 * MS), HELD);
        board.poll(81 * MS, HELD);
        assert_eq!(board.reason, Some(Reason::Watchdog));
        assert!(!board.gate());
        let mut board = moving();
        board.telemetry(31 * MS, sample(30 * MS));
        let mut r = message(MOVE, 3, 32 * MS);
        r.words[4] = 44 * MS;
        board.operator(32 * MS, r, HELD);
        let out = board.step(40 * MS, HELD);
        assert_eq!(out.words[4], 44 * MS);
        board.poll(44 * MS, HELD);
        assert_eq!(board.reason, Some(Reason::Expired));
        assert!(!board.gate());
    }
    #[test]
    fn one_held_encoder_value_does_not_establish_standstill() {
        let mut cfg = config();
        cfg.limits.sensor_age_ns = 100 * MS;
        let mut board = Local::new(cfg, 789).unwrap();
        board.step(0, FREE);
        board.telemetry(MS, sample(0));
        let at = 30 * MS;
        let reply = board.operator(at, message(ARM, 1, at), FREE);
        assert_eq!(reply.words[5], 0);
        assert_eq!(reasons(reply.words[7]), Some(Reason::MissingSensor));
        board.poll(at + MS, HELD);
        assert!(!board.gate());
    }
    #[test]
    fn controller_needs_a_fresh_edge_and_real_pod_feedback() {
        let mut board = idle();
        assert_eq!(
            board
                .operator(22 * MS, message(ARM, 1, 22 * MS), HELD)
                .words[5],
            0
        );
        assert!(!board.gate());
        let mut board = moving();
        board.poll(31 * MS, Contact { stop: true, ..HELD });
        assert!(!board.gate());
        board.operator(32 * MS, message(MOVE, 3, 32 * MS), HELD);
        assert!(!board.gate());
        // An in-flight request cannot overwrite the cause of the stop.
        assert_eq!(board.reason, Some(Reason::LocalStop));
        let mut board = moving();
        board.poll(46 * MS, HELD);
        assert!(!board.gate());
        assert_eq!(board.reason, Some(Reason::StaleSensor));
    }
}
