//! Wired bench I/O. A live port has a forward clock and no checkpoint.
//! The only host-to-device messages are a disconnected-fixture query
//! and simulated feedback. A capture has no I/O handle or port address.
use super::{Cancellation, PortLease, lease, ports};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

#[path = "../../firmware/c3/src/loopback.rs"]
pub mod wire;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Feedback {
    pub speed: [i32; 2],
    pub mv: u32,
    pub stop: bool,
}
impl Feedback {
    pub fn from_si(rad_s: [f64; 2], v: f64, stop: bool) -> Result<Self, String> {
        if !rad_s.iter().all(|x| x.abs() <= 1e6) || !(0.0..=1e6).contains(&v) {
            return Err("Simulated feedback is outside the wired range.".into());
        }
        Ok(Self {
            speed: rad_s.map(|x| (x * 1000.).round() as i32),
            mv: (v * 1000.).round() as u32,
            stop,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tick {
    pub seq: u32,
    pub input: Feedback,
    pub due_ns: u64,
    pub dispatch_ns: u64,
    pub finish_ns: u64,
    pub device_us: Option<u64>,
    pub response: Option<[i16; 2]>,
    pub stopped: Option<bool>,
    pub discarded: u32,
    pub error: Option<String>,
    pub model_done_ns: u64,
}
impl Tick {
    pub fn jitter(&self) -> i128 {
        i128::from(self.dispatch_ns) - i128::from(self.due_ns)
    }
    pub fn overrun(&self, period: u64) -> bool {
        self.model_done_ns > self.due_ns.saturating_add(period)
    }
    pub fn accepted(&self, period: u64) -> bool {
        self.error.is_none()
            && self.response.is_some()
            && self.finish_ns <= self.due_ns.saturating_add(period)
    }
    pub fn check(
        &self,
        period: u64,
        seq: u32,
        input: Feedback,
        prior_us: Option<u64>,
    ) -> Result<(), String> {
        let Some(due) = period.checked_mul(u64::from(seq.saturating_sub(1))) else {
            return Err("Clock overflow.".into());
        };
        if self.seq != seq
            || seq == 0
            || self.due_ns != due
            || self.input != input
            || self.dispatch_ns < due
            || self.finish_ns < self.dispatch_ns
            || self.model_done_ns < self.finish_ns
            || self.stopped.is_some() != self.response.is_some()
            || self.response.is_some() != self.device_us.is_some()
            || self
                .response
                .is_some_and(|v| v.iter().any(|d| d.unsigned_abs() > 10000))
            || self.stopped == Some(true) && self.response != Some([0; 2])
            || self.error.is_none()
                && (self.response.is_none()
                    || input.stop && self.stopped != Some(true)
                    || prior_us.zip(self.device_us).is_some_and(|(a, b)| b <= a))
        {
            return Err(format!(
                "Invalid timed capture or first divergent encoder input at sample {seq}."
            ));
        }
        Ok(())
    }
}
pub struct Live<P = Box<dyn serialport::SerialPort>> {
    port: P,
    _lease: PortLease,
    token: u64,
    clock: Instant,
    seq: u32,
    prior_us: u64,
    period: u64,
    cancel: Cancellation,
    bytes: wire::Receiver,
}
impl Live {
    pub fn connect(
        path: &str,
        period: u64,
        confirmed_disconnected: bool,
        cancel: Cancellation,
    ) -> Result<Self, String> {
        cancel.check()?;
        if !confirmed_disconnected || !(20_000_000..=500_000_000).contains(&period) {
            return Err(
                "Disconnect the physical drives and use a wired period of 20 to 500 ms.".into(),
            );
        }
        if !ports()?.iter().any(|p| p.path == path) {
            return Err("Choose a currently listed serial port.".into());
        }
        let guard = lease(path)?;
        let port = serialport::new(path, 115200)
            .dtr_on_open(false)
            .timeout(Duration::from_millis(3))
            .open()
            .map_err(|e| format!("Cannot open the isolated fixture · {e}"))?;
        Self::handshake(port, guard, period, cancel)
    }
}

impl<P: Read + Write> Live<P> {
    fn handshake(
        port: P,
        guard: PortLease,
        period: u64,
        cancel: Cancellation,
    ) -> Result<Self, String> {
        let token = (uuid::Uuid::new_v4().as_u128() as u64).max(1);
        let mut live = Self {
            port,
            _lease: guard,
            token,
            clock: Instant::now(),
            seq: 0,
            prior_us: 0,
            period,
            cancel,
            bytes: wire::Receiver::new(),
        };
        let query = wire::Sample {
            session: token,
            sequence: 0,
            speed: [0; 2],
            mv: 0,
            stop: true,
        };
        let ack=live.exchange(query,1_000_000_000,&mut 0)?.ok_or("The dedicated isolated fixture did not answer. Check its disconnect contact and serial link.")?;
        if !ack.stopped || ack.duty != [0; 2] {
            return Err("The fixture did not report disconnected zero outputs.".into());
        }
        live.prior_us = ack.micros;
        live.clock = Instant::now();
        Ok(live)
    }
    pub fn now(&self) -> u64 {
        self.clock.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
    }
    pub fn rewind(&self, _: u64) -> Result<(), String> {
        Err("Rewind is disabled across a live controller. End the connection and replay its capture.".into())
    }
    fn exchange(
        &mut self,
        sample: wire::Sample,
        deadline: u64,
        discarded: &mut u32,
    ) -> Result<Option<wire::Reply>, String> {
        self.cancel.check()?;
        if self.now() >= deadline {
            return Ok(None);
        }
        self.port
            .write_all(&sample.bytes())
            .map_err(|e| format!("Feedback write failed · {e}"))?;
        let mut buffer = [0u8; wire::SIZE];
        while self.now() < deadline {
            self.cancel.check()?;
            match self.port.read(&mut buffer) {
                Ok(0) => return Err("Controller disconnected.".into()),
                Ok(count) => {
                    for &b in &buffer[..count] {
                        if let Some(reply) = self.bytes.response(b) {
                            if reply.session == sample.session && reply.sequence == sample.sequence
                            {
                                return Ok(Some(reply));
                            }
                            *discarded = discarded.saturating_add(1);
                        }
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(format!("Feedback read failed · {e}")),
            }
        }
        Ok(None)
    }
    pub fn next(&mut self, input: Feedback) -> Result<Tick, String> {
        let due_ns = u64::from(self.seq)
            .checked_mul(self.period)
            .ok_or("Live time overflow.")?;
        let deadline = due_ns
            .checked_add(self.period)
            .ok_or("Live time overflow.")?;
        while self.now() < due_ns {
            self.cancel.check()?;
            std::thread::sleep(Duration::from_nanos(
                due_ns.saturating_sub(self.now()).min(3_000_000),
            ));
        }
        self.cancel.check()?;
        self.seq = self.seq.checked_add(1).ok_or("Sequence overflow.")?;
        let seq = self.seq;
        let sample = wire::Sample {
            session: self.token,
            sequence: seq,
            speed: input.speed,
            mv: input.mv,
            stop: input.stop,
        };
        let dispatch_ns = self.now();
        let mut discarded = 0;
        let answer = self.exchange(sample, deadline, &mut discarded);
        let finish_ns = self.now();
        let (device_us, response, stopped, error) = match answer {
            Ok(Some(out)) => {
                let error = if out.micros <= self.prior_us {
                    Some("Controller clock did not increase.".into())
                } else if input.stop && !out.stopped {
                    Some("Controller did not acknowledge stop.".into())
                } else if finish_ns > deadline {
                    Some("Late sample discarded.".into())
                } else {
                    None
                };
                self.prior_us = out.micros;
                (Some(out.micros), Some(out.duty), Some(out.stopped), error)
            }
            Ok(None) => (None, None, None, Some("Sample missing at deadline.".into())),
            Err(why) => (None, None, None, Some(why)),
        };
        Ok(Tick {
            seq,
            input,
            due_ns,
            dispatch_ns,
            finish_ns,
            device_us,
            response,
            stopped,
            discarded,
            error,
            model_done_ns: finish_ns,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fixture {
        board: wire::Controller,
        packets: std::collections::VecDeque<u8>,
        writes: usize,
        unsafe_ack: bool,
    }

    impl Write for Fixture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let sample = wire::Sample::read(bytes.try_into().unwrap()).unwrap();
            let us = 10 + u64::from(sample.sequence) * 20_000;
            let mut reply = self.board.tick(sample, us, true).unwrap();
            if self.unsafe_ack {
                reply.stopped = false;
            }
            if sample.sequence != 0 {
                // Queue a stale reply first. It cannot replace the current one.
                self.packets.extend(
                    wire::Reply {
                        sequence: sample.sequence - 1,
                        ..reply
                    }
                    .bytes(),
                );
            }
            self.packets.extend(reply.bytes());
            self.writes += 1;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Read for Fixture {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            // Frames may span reads, including the stale/current boundary.
            let n = bytes.len().min(7);
            self.packets.read(&mut bytes[..n])
        }
    }

    #[test]
    fn isolated_link_requires_a_zero_stop_and_never_rewinds_or_resends() {
        let name = format!("synthetic-{}", uuid::Uuid::new_v4());
        let cancel = Cancellation::default();
        let period = 500_000_000;
        assert!(
            Live::connect(&name, period, false, cancel.clone())
                .err()
                .unwrap()
                .contains("Disconnect")
        );
        let unconfirmed = Fixture {
            unsafe_ack: true,
            ..Fixture::default()
        };
        assert!(
            Live::handshake(unconfirmed, lease(&name).unwrap(), period, cancel.clone())
                .err()
                .unwrap()
                .contains("zero outputs")
        );
        let mut link = Live::handshake(
            Fixture::default(),
            lease(&name).unwrap(),
            period,
            cancel.clone(),
        )
        .unwrap();
        assert!(lease(&name).is_err());
        let input = Feedback::from_si([0.; 2], 5., false).unwrap();
        let tick = link.next(input).unwrap();
        tick.check(period, 1, input, Some(10)).unwrap();
        assert!(tick.accepted(period));
        assert_eq!(tick.device_us, Some(20_010));
        assert_eq!(tick.response, Some([2000; 2]));
        assert_eq!(tick.discarded, 1);
        assert!(link.rewind(0).unwrap_err().contains("disabled"));
        cancel.cancel();
        assert!(link.next(input).unwrap_err().contains("cancelled"));
        assert_eq!(link.seq, 1);
        assert_eq!(link.port.writes, 2);
        drop(link);
        assert!(lease(&name).is_ok());
    }

    #[test]
    fn isolated_protocol_rejects_connected_contact_and_drops_latch_stop() {
        let mut board = wire::Controller::default();
        let mut sample = wire::Sample {
            session: 5,
            sequence: 0,
            speed: [0; 2],
            mv: 0,
            stop: true,
        };
        assert!(board.tick(sample, 0, false).is_none());
        let out = board.tick(sample, 10, true).unwrap();
        assert!(out.stopped);
        sample.sequence = 1;
        sample.stop = false;
        sample.mv = 5000;
        let out = board.tick(sample, 20010, true).unwrap();
        assert_eq!(out.duty, [2000; 2]);
        assert!(board.tick(sample, 20011, true).is_none());
        let mut reader = wire::Receiver::new();
        for b in [1, 2, 3] {
            assert!(reader.response(b).is_none())
        }
        assert_eq!(
            out.bytes().into_iter().find_map(|b| reader.response(b)),
            Some(out)
        );
        sample.sequence = 3;
        assert!(board.tick(sample, 60010, true).unwrap().stopped);
        sample.sequence = 4;
        assert!(board.tick(sample, 80010, true).unwrap().stopped);
    }
}
