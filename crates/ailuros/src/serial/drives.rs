//! One directly attached paired controller. Monitoring only queries state.
//! Physical requests have no deserializer or durable queue. Each request
//! is bound to the board time and epoch actually seen by its caller.
use super::{PortLease, lease, ports};
use crate::{
    Result,
    local::{self, Config, Decoder, Packet},
    motion::{Mode, Owner, Reason, Request},
};
use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Disabled,
    Pending,
    Enabled,
}
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub identity: u64,
    pub epoch: u64,
    pub now: u64,
    pub until: u64,
    pub phase: Phase,
    pub mode: Mode,
    pub reason: Option<Reason>,
    pub speeds: [f64; 2],
    pub capture: Option<u64>,
    pub gate: bool,
}
impl Report {
    fn read(p: Packet, seq: u64) -> Result<Self> {
        let [
            identity,
            epoch,
            reply,
            now,
            until,
            phase,
            mode,
            reason,
            left,
            right,
            capture,
            gate,
        ] = p.words;
        let phase = match phase {
            0 => Phase::Disabled,
            1 => Phase::Pending,
            2 => Phase::Enabled,
            _ => return Err("Unknown local enable state.".into()),
        };
        let mode = match mode {
            0 => Mode::Idle,
            1 => Mode::Following,
            2 => Mode::Stopping,
            3 => Mode::Stopped,
            _ => return Err("Unknown controller state.".into()),
        };
        let reason = if reason == 0 {
            None
        } else {
            Some(local::reasons(reason).ok_or("Unknown local stop reason.")?)
        };
        let speeds = [left, right].map(f64::from_bits);
        let capture = (capture != u64::MAX).then_some(capture);
        if p.kind != local::REPORT
            || seq != reply
            || epoch == 0
            || identity == 0
            || gate > 1
            || speeds.iter().any(|v| !v.is_finite())
            || capture.is_some_and(|t| t > now)
            || (phase != Phase::Disabled && until <= now)
            || (gate != 0
                && (phase != Phase::Enabled
                    || mode != Mode::Following
                    || reason.is_some()
                    || capture.is_none()))
        {
            return Err(
                "The local report is inconsistent or belongs to a different request.".into(),
            );
        }
        Ok(Self {
            identity,
            epoch,
            now,
            until,
            phase,
            mode,
            reason,
            speeds,
            capture,
            gate: gate != 0,
        })
    }
    pub fn line(&self) -> String {
        let stop = match self.reason {
            Some(r) => format!("{r:?}"),
            None => "none".into(),
        };
        let age = self
            .capture
            .map_or_else(|| "missing".into(), |ns| format!("{} ns", self.now - ns));
        format!(
            "{:016x} · {:?} · {:?} · drive gate {} · reason {stop}\nClock {} ns · {} ns remaining · wheels {:.4}, {:.4} rad/s · observation age {age}",
            self.identity,
            self.phase,
            self.mode,
            if self.gate { "on" } else { "off" },
            self.now,
            self.until.saturating_sub(self.now),
            self.speeds[0],
            self.speeds[1]
        )
    }
}

#[derive(Clone, Copy)]
struct Activation {
    config: Config,
    owner: Owner,
    duration: u64,
}
impl Activation {
    fn message(&self, kind: u8, r: Report, seq: u64) -> Packet {
        let mut p = Packet::new(kind);
        p.words[0] = self.config.limits.identity;
        p.words[1] = r.epoch;
        p.words[2] = seq;
        p.words[3] = r.now;
        p.words[4] = r.until;
        p.words[5] = match self.owner {
            Owner::Workspace => 1,
            Owner::Karma => 2,
            Owner::Delegate => 3,
        };
        p
    }
    fn arm(&self, r: Report, seq: u64) -> Result<Packet> {
        if !self.config.valid()
            || r.identity != self.config.limits.identity
            || r.phase != Phase::Disabled
            || r.gate
            || self.duration < self.config.limits.period_ns
            || self.duration > self.config.activation_ns
        {
            return Err("Release enable and check the configuration, disabled state and activation duration.".into());
        }
        let mut p = self.message(local::ARM, r, seq);
        p.words[4] = r
            .now
            .checked_add(self.duration)
            .ok_or("Board clock exhausted.")?;
        Ok(p)
    }
    fn demand(
        &self,
        r: Report,
        from: Owner,
        forward_mm_s: f64,
        yaw_rad_s: f64,
        duration: u64,
    ) -> Result<Demand> {
        let l = self.config.limits;
        if from != self.owner
            || r.identity != l.identity
            || r.phase != Phase::Enabled
            || r.reason.is_some()
        {
            return Err("The selected requester has no current local enable.".into());
        }
        let until = r.now.checked_add(duration).ok_or("Lease too long.")?;
        let request = Request {
            owner: from,
            issued_ns: r.now,
            until_ns: until,
            sequence: 0,
            forward_m_s: forward_mm_s * 0.001,
            yaw_rad_s,
        };
        if duration < l.period_ns
            || until > r.until
            || !forward_mm_s.is_finite()
            || !yaw_rad_s.is_finite()
            || request.forward_m_s.abs() > l.speed_m_s
            || yaw_rad_s.abs() > l.steering_rad_s
            || l.speeds(request)
                .iter()
                .zip(l.radius_m)
                .any(|(w, r)| !w.is_finite() || w.abs() * r > l.speed_m_s)
        {
            return Err("Keep both wheel speeds, turn and lease inside the active limits and remaining time.".into());
        }
        Ok(Demand {
            seen: r,
            request,
            submitted: Instant::now(),
        })
    }
    fn movement(&self, d: Demand, last: Report, seq: u64) -> Result<Packet> {
        if d.submitted.elapsed() >= Duration::from_nanos(self.config.limits.command_age_ns)
            || d.seen.epoch != last.epoch
            || d.seen.identity != last.identity
            || last.phase != Phase::Enabled
            || d.request.until_ns <= last.now
            || d.seen.until != last.until
            || last.now.saturating_sub(d.request.issued_ns) > self.config.limits.command_age_ns
        {
            return Err("A queued request is late or its activation has ended.".into());
        }
        let mut p = self.message(local::MOVE, d.seen, seq);
        p.words[4] = d.request.until_ns;
        p.words[6] = d.request.forward_m_s.to_bits();
        p.words[7] = d.request.yaw_rad_s.to_bits();
        Ok(p)
    }
}
struct Demand {
    seen: Report,
    request: Request,
    submitted: Instant,
}

struct Wire {
    port: Box<dyn serialport::SerialPort>,
    receiver: Decoder,
    _lease: PortLease,
}
impl Wire {
    fn open(path: &str) -> Result<Self> {
        if !ports()?.iter().any(|p| p.path == path) {
            return Err("Choose a currently listed local serial port.".into());
        }
        let guard = lease(path)?;
        let port = serialport::new(path, local::BAUD)
            .dtr_on_open(false)
            .timeout(Duration::from_millis(3))
            .open()
            .map_err(|e| format!("Local controller unavailable · {e}"))?;
        Ok(Self {
            port,
            receiver: Decoder::new(),
            _lease: guard,
        })
    }
    fn exchange(&mut self, p: Packet, timeout: Duration) -> Result<Report> {
        let started = Instant::now();
        self.port
            .write_all(&p.frame())
            .map_err(|e| format!("Local link write failed · {e}"))?;
        let mut chunk = [0; local::BYTES];
        while started.elapsed() < timeout {
            match self.port.read(&mut chunk) {
                Ok(0) => return Err("Local controller disconnected.".into()),
                Ok(n) => {
                    for &byte in &chunk[..n] {
                        if let Some(reply) = self.receiver.push(byte) {
                            if started.elapsed() >= timeout {
                                return Err("Local report arrived after the deadline.".into());
                            }
                            return Report::read(reply, p.words[2]);
                        }
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(format!("Local link read failed · {e}")),
            }
        }
        Err("No timely local report. Check the machine's stop and link state directly.".into())
    }
    fn status(&mut self, seq: u64) -> Result<Report> {
        let mut query = Packet::new(local::STATUS);
        query.words[2] = seq;
        self.exchange(query, Duration::from_millis(300))
    }
}
#[derive(Debug, Clone, Default)]
pub struct State {
    pub latest: Option<Report>,
    pub ended: bool,
    pub message: String,
}
struct Shared {
    state: State,
    attended: Instant,
    cancel: bool,
}
impl Shared {
    // Both threads observe the same expiry. A late redraw cannot revive
    // a window while the I/O thread is waiting for a device reply.
    fn present(&mut self) -> bool {
        self.cancel |= self.attended.elapsed() >= Duration::from_millis(250);
        !self.cancel && !self.state.ended
    }
}
type View = Arc<Mutex<Shared>>;
fn lock(view: &View) -> std::sync::MutexGuard<'_, Shared> {
    view.lock().unwrap_or_else(|e| e.into_inner())
}
fn present(view: &View) -> bool {
    lock(view).present()
}
struct Link {
    view: View,
    // A bounded, volatile handoff. The receiver is destroyed on any stop.
    send: SyncSender<Demand>,
}
impl Link {
    fn connect(port: &str, act: Option<Activation>) -> Result<Self> {
        if port.trim().is_empty() {
            return Err("Choose a locally attached controller port.".into());
        }
        let path = port.trim().to_owned();
        let (send, receive) = sync_channel(1);
        let view = Arc::new(Mutex::new(Shared {
            state: State {
                message: "Waiting for a local report.".into(),
                ..State::default()
            },
            attended: Instant::now(),
            cancel: false,
        }));
        let thread_view = view.clone();
        thread::Builder::new()
            .name("ailuros-local-drive".into())
            .spawn(move || {
                let result = serve(&path, act, &thread_view, receive);
                let mut shared = lock(&thread_view);
                shared.state.ended = true;
                shared.state.message =
                    result.unwrap_or_else(|e| format!("Control link closed · {e}"));
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { view, send })
    }
    fn observe(&self) -> State {
        let mut shared = lock(&self.view);
        if shared.present() {
            shared.attended = Instant::now();
        }
        shared.state.clone()
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        lock(&self.view).cancel = true;
    }
}
pub struct Monitor(Link);
impl Monitor {
    pub fn connect(port: &str) -> Result<Self> {
        Link::connect(port, None).map(Self)
    }
    pub fn observe(&self) -> State {
        self.0.observe()
    }
}
pub struct Control {
    link: Link,
    activation: Activation,
}
impl Control {
    /// The board still needs a fresh physical enable edge while both
    /// calibrated drives are at rest. This call carries no motion.
    pub fn arm(port: &str, config: Config, owner: Owner, window_ns: u64) -> Result<Self> {
        if !config.valid() || !(config.limits.period_ns..=config.activation_ns).contains(&window_ns)
        {
            return Err("Choose a window inside the installed profile.".into());
        }
        let activation = Activation {
            config,
            owner,
            duration: window_ns,
        };
        Ok(Self {
            link: Link::connect(port, Some(activation))?,
            activation,
        })
    }
    pub fn observe(&self) -> State {
        self.link.observe()
    }
    pub fn owner(&self) -> Owner {
        self.activation.owner
    }
    pub fn request(
        &self,
        from: Owner,
        forward_mm_s: f64,
        left_rad_s: f64,
        lease_ns: u64,
    ) -> Result<()> {
        let mut shared = lock(&self.link.view);
        if !shared.present() {
            return Err("Local supervision has ended.".into());
        }
        let seen = shared
            .state
            .latest
            .ok_or("Wait for the local enable report.")?;
        let d = self
            .activation
            .demand(seen, from, forward_mm_s, left_rad_s, lease_ns)?;
        self.link
            .send
            .try_send(d)
            .map_err(|_| "A request is pending or the window has ended.".to_owned())
    }
    pub fn withdraw(&self) {
        lock(&self.link.view).cancel = true;
    }
}

fn serve(
    path: &str,
    act: Option<Activation>,
    view: &View,
    requests: Receiver<Demand>,
) -> Result<String> {
    let mut serial = Wire::open(path)?;
    let mut seq = (uuid::Uuid::new_v4().as_u128() as u64 >> 1).max(1);
    if !present(view) {
        return Ok("Closed before opening a window.".into());
    }
    let mut last = serial.status(seq)?;
    lock(view).state = State {
        latest: Some(last),
        message: "Reading local state.".into(),
        ..State::default()
    };
    let Some(act) = act else {
        while present(view) {
            thread::sleep(Duration::from_millis(90));
            if !present(view) {
                break;
            }
            seq = seq.wrapping_add(1);
            let observed = serial.status(seq)?;
            if observed.identity != last.identity || observed.now < last.now {
                return Err("Board changed or restarted. Reconnect the monitor explicitly.".into());
            }
            last = observed;
            lock(view).state.latest = Some(last);
        }
        return Ok("Monitoring ended.".into());
    };
    if !present(view) {
        return Ok("Activation withdrawn.".into());
    }
    seq += 1;
    let arm = act.arm(last, seq)?;
    let watchdog = Duration::from_nanos(act.config.limits.watchdog_ns);
    let interval = (watchdog / 3)
        .min(Duration::from_nanos(act.config.limits.command_age_ns) / 2);
    let mut closed = false;
    let result = (|| {
        let mut packet = arm;
        loop {
            if !present(view) {
                return Ok("Activation withdrawn or local view closed.".to_owned());
            }
            let start = Instant::now();
            let next = serial.exchange(packet, watchdog)?;
            if next.identity != last.identity || next.now < last.now {
                return Err("The attached board changed or restarted.".into());
            }
            if next.phase == Phase::Disabled {
                closed = true;
                lock(view).state.latest = Some(next);
                return Ok(format!("Window closed by the board · {:?}", next.reason));
            }
            if next.epoch != last.epoch || next.until != arm.words[4] || next.now >= next.until {
                return Err("The controller no longer reports the requested window.".into());
            }
            last = next;
            {
                let mut s = lock(view);
                s.state.latest = Some(last);
                s.state.message = if last.phase == Phase::Pending {
                    "Pending · press and hold the machine enable to grant this window.".into()
                } else {
                    format!(
                        "Locally enabled for {:?}. A new request is required for each move.",
                        act.owner
                    )
                };
            }
            seq += 1;
            // Only heartbeat packets are periodic. They cannot extend a
            // request, replace an enable or move the window deadline.
            packet = loop {
                if !present(view) {
                    return Ok("Operator withdrew control.".into());
                }
                match requests.try_recv() {
                    Ok(request) => break act.movement(request, last, seq)?,
                    Err(TryRecvError::Disconnected) => return Ok("Controller view closed.".into()),
                    Err(TryRecvError::Empty) => {}
                }
                if start.elapsed() >= interval {
                    break act.message(local::HEARTBEAT, last, seq);
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
    })();
    if !closed {
        let cancel = act.message(local::WITHDRAW, last, seq + 1);
        match serial.exchange(cancel, watchdog) {
            Ok(report) if report.phase == Phase::Disabled && !report.gate => {
                lock(view).state.latest = Some(report)
            }
            _ => {
                return Err(format!(
                    "{} · Withdrawal unconfirmed. Check the independent stop at the machine.",
                    match result {
                        Ok(v) | Err(v) => v,
                    }
                ));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Limits;
    const MS: u64 = 1_000_000;
    fn activation() -> Activation {
        Activation {
            config: Config {
                limits: Limits {
                    identity: 33,
                    period_ns: 10 * MS,
                    command_age_ns: 50 * MS,
                    sensor_age_ns: 30 * MS,
                    watchdog_ns: 30 * MS,
                    track_m: 0.2,
                    radius_m: [0.05; 2],
                    speed_m_s: 0.25,
                    steering_rad_s: 1.,
                    acceleration_m_s2: 0.5,
                    current_a: 1.,
                    temperature_k: 340.,
                    workspace_m: [-1., -1., 1., 1.],
                    braking_m: 0.1,
                    kp: 1.,
                    ki: 0.,
                    filter: 0.5,
                    max_duty: 0.7,
                },
                pods: [11, 12],
                scales: [4096.; 2],
                activation_ns: 900 * MS,
            },
            owner: Owner::Workspace,
            duration: 600 * MS,
        }
    }
    #[test]
    fn a_late_display_poll_cannot_refresh_an_expired_window() {
        let (send, _receive) = sync_channel(1);
        let link = Link {
            send,
            view: Arc::new(Mutex::new(Shared {
                state: State::default(),
                attended: Instant::now() - Duration::from_millis(251),
                cancel: false,
            })),
        };
        let _ = link.observe();
        assert!(!present(&link.view));
        assert!(lock(&link.view).cancel);
    }
    #[test]
    fn live_only_request_keeps_original_issue_time_and_window() {
        let mut a = activation();
        let mut r = Report {
            identity: 33,
            epoch: 15,
            now: 100 * MS,
            until: 0,
            phase: Phase::Disabled,
            mode: Mode::Idle,
            reason: Some(Reason::Disabled),
            speeds: [0.; 2],
            capture: Some(90 * MS),
            gate: false,
        };
        let arm = a.arm(r, 1).unwrap();
        assert_eq!(arm.words[4], 700 * MS);
        r.phase = Phase::Pending;
        r.until = arm.words[4];
        assert!(a.demand(r, Owner::Workspace, 50., 0., 100 * MS).is_err());
        r.phase = Phase::Enabled;
        r.reason = None;
        for owner in [Owner::Delegate, Owner::Workspace, Owner::Karma] {
            a.owner = owner;
            let d = a.demand(r, owner, 50., 0., 100 * MS).unwrap();
            let mut now = r;
            now.now += 10 * MS;
            let p = a.movement(d, now, 3).unwrap();
            assert_eq!(local::owner(p.words[5]), Some(owner));
            assert_eq!(p.words[3], 100 * MS);
            assert_eq!(p.words[4], 200 * MS);
            assert_eq!(f64::from_bits(p.words[6]), 0.05);
            let d = a.demand(r, owner, 50., 0., 100 * MS).unwrap();
            now.epoch += 1;
            assert!(a.movement(d, now, 4).is_err());
            assert!(a.demand(r, owner, 240., 0.5, 100 * MS).is_err());
            assert!(a.demand(r, owner, 50., 0., 601 * MS).is_err());
        }
        assert!(a.demand(r, Owner::Workspace, 50., 0., 100 * MS).is_err());
    }
}
