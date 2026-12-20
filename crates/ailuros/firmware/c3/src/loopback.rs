//! Isolated bench controller. Both sides compile this exact wire format.
//! Nothing here can address a motor, open a port or arm physical motion.
//! Sequence zero is the isolation handshake. Units are milliradians per
//! second, millivolts and signed ten-thousandths of bridge duty.
pub const SIZE: usize = 36;
pub type Packet = [u8; SIZE];
const SAMPLE: [u8; 4] = *b"SI01";
const ISOLATED: [u8; 4] = *b"IS01";

fn finish(p: &mut Packet) {
    let mut total = 0u16;
    for &b in &p[..34] {
        total = total.wrapping_add(u16::from(b));
    }
    p[34..].copy_from_slice(&total.to_le_bytes());
}
fn valid(p: &Packet, tag: [u8; 4]) -> bool {
    let mut copy = *p;
    finish(&mut copy);
    copy == *p && p[..4] == tag && p[4..12] != [0; 8]
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub session: u64,
    pub sequence: u32,
    pub speed: [i32; 2],
    pub mv: u32,
    pub stop: bool,
}
impl Sample {
    pub fn bytes(self) -> Packet {
        let mut p = [0; SIZE];
        p[..4].copy_from_slice(&SAMPLE);
        p[4..12].copy_from_slice(&self.session.to_le_bytes());
        p[12..16].copy_from_slice(&self.sequence.to_le_bytes());
        p[16..20].copy_from_slice(&self.speed[0].to_le_bytes());
        p[20..24].copy_from_slice(&self.speed[1].to_le_bytes());
        p[24..28].copy_from_slice(&self.mv.to_le_bytes());
        p[28] = u8::from(self.stop);
        finish(&mut p);
        p
    }
    pub fn read(p: &Packet) -> Option<Self> {
        if !valid(p, SAMPLE) || p[28] > 1 || p[29..34] != [0; 5] {
            return None;
        }
        Some(Self {
            session: u64::from_le_bytes(p[4..12].try_into().ok()?),
            sequence: u32::from_le_bytes(p[12..16].try_into().ok()?),
            speed: [
                i32::from_le_bytes(p[16..20].try_into().ok()?),
                i32::from_le_bytes(p[20..24].try_into().ok()?),
            ],
            mv: u32::from_le_bytes(p[24..28].try_into().ok()?),
            stop: p[28] == 1,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub session: u64,
    pub sequence: u32,
    pub micros: u64,
    pub duty: [i16; 2],
    pub stopped: bool,
}
impl Reply {
    pub fn bytes(self) -> Packet {
        let mut p = [0; SIZE];
        p[..4].copy_from_slice(&ISOLATED);
        p[4..12].copy_from_slice(&self.session.to_le_bytes());
        p[12..16].copy_from_slice(&self.sequence.to_le_bytes());
        p[16..24].copy_from_slice(&self.micros.to_le_bytes());
        p[24..26].copy_from_slice(&self.duty[0].to_le_bytes());
        p[26..28].copy_from_slice(&self.duty[1].to_le_bytes());
        p[28] = u8::from(self.stopped);
        finish(&mut p);
        p
    }
    pub fn read(p: &Packet) -> Option<Self> {
        if !valid(p, ISOLATED) || p[28] > 1 || p[29..34] != [0; 5] {
            return None;
        }
        let duty = [
            i16::from_le_bytes(p[24..26].try_into().ok()?),
            i16::from_le_bytes(p[26..28].try_into().ok()?),
        ];
        if duty.iter().any(|x| x.unsigned_abs() > 10000) || (p[28] == 1 && duty != [0; 2]) {
            return None;
        }
        Some(Self {
            session: u64::from_le_bytes(p[4..12].try_into().ok()?),
            sequence: u32::from_le_bytes(p[12..16].try_into().ok()?),
            micros: u64::from_le_bytes(p[16..24].try_into().ok()?),
            duty,
            stopped: p[28] == 1,
        })
    }
}

pub struct Receiver {
    bytes: [u8; SIZE],
    len: usize,
}
impl Receiver {
    pub const fn new() -> Self {
        Self {
            bytes: [0; SIZE],
            len: 0,
        }
    }
    fn push(&mut self, b: u8, tag: [u8; 4]) -> Option<Packet> {
        self.bytes[self.len] = b;
        self.len += 1;
        if self.len != SIZE {
            return None;
        }
        if valid(&self.bytes, tag) {
            self.len = 0;
            return Some(self.bytes);
        }
        self.bytes.copy_within(1.., 0);
        self.len -= 1;
        None
    }
    pub fn request(&mut self, b: u8) -> Option<Sample> {
        Sample::read(&self.push(b, SAMPLE)?)
    }
    pub fn response(&mut self, b: u8) -> Option<Reply> {
        Reply::read(&self.push(b, ISOLATED)?)
    }
}
#[derive(Default)]
pub struct Controller {
    session: u64,
    sequence: u32,
    stopped: bool,
    control: Option<crate::motion::Pair>,
}
impl Controller {
    pub fn poll(&mut self, micros: u64, isolated: bool) {
        if let Some(control) = &mut self.control {
            let ns = micros.saturating_mul(1000);
            if !isolated {
                control.trip(ns, crate::motion::Reason::LocalStop);
                self.stopped = true;
            } else if control.supervise(ns).is_some() {
                self.stopped = true;
            }
        }
    }
    pub fn tick(&mut self, s: Sample, micros: u64, isolated: bool) -> Option<Reply> {
        self.poll(micros, isolated);
        let ns = micros.checked_mul(1000)?;
        if !isolated {
            self.stopped = true;
            return None;
        }
        if s.sequence == 0 {
            if !s.stop || s.mv != 0 || s.speed != [0; 2] || self.session == s.session {
                return None;
            }
            let mut control = crate::motion::Pair::new(crate::motion::Limits {
                identity: s.session,
                track_m: 0.2,
                radius_m: [0.05; 2],
                period_ns: 20_000_000,
                watchdog_ns: 800_000_000,
                command_age_ns: 100_000_000,
                sensor_age_ns: 800_000_000,
                speed_m_s: 2.,
                steering_rad_s: 2.,
                acceleration_m_s2: 5.,
                current_a: 2.,
                temperature_k: 340.,
                workspace_m: [-5., -5., 5., 5.],
                braking_m: 0.1,
                kp: 0.1,
                ki: 0.,
                filter: 1.,
                max_duty: 0.5,
            });
            control
                .enable(ns, ns.checked_add(35_000_000_000)?, s.session)
                .ok()?;
            self.control = Some(control);
            self.session = s.session;
            self.sequence = 0;
            self.stopped = false;
        } else {
            if self.session != s.session || s.sequence <= self.sequence {
                return None;
            }
            self.stopped |= s.sequence != self.sequence.saturating_add(1) || s.stop || s.mv == 0;
            self.sequence = s.sequence;
        }
        let stopped = self.stopped || self.sequence == 0;
        let duty = if stopped {
            [0; 2]
        } else {
            // Explicit bench-only assumptions. Only the encoder rate is
            // returned by the simulated plant. There is no physical driver.
            let obs = crate::motion::Observation {
                identity: s.session,
                captured_ns: ns,
                wheel_rad_s: s.speed.map(|v| f64::from(v) * 0.001),
                current_a: [0.; 2],
                temperature_k: [300.; 2],
                location_m: [0.; 2],
            };
            let r = crate::motion::Request {
                owner: crate::motion::Owner::Delegate,
                sequence: u64::from(s.sequence),
                issued_ns: ns,
                until_ns: ns.checked_add(800_000_000)?,
                forward_m_s: 0.1,
                yaw_rad_s: 0.,
            };
            let step = self.control.as_mut()?.update(ns, Some(obs), Some(r));
            self.stopped = step.mode != crate::motion::Mode::Following;
            step.duty.map(|d| (d * 10000.) as i16)
        };
        Some(Reply {
            session: s.session,
            sequence: s.sequence,
            micros,
            duty,
            stopped: stopped || self.stopped,
        })
    }
}
