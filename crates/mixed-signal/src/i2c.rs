//! Bounded capture of two settled digital receiver outputs on the kernel nanosecond axis.
use super::{Circuit, Logic};
use Logic::{High, Low};
use std::collections::VecDeque;
use std::io::{self, Write};
const HEADER: &str = "$timescale 1ns $end\n$scope module i2c $end\n$var wire 1 c SCL $end\n$var wire 1 d SDA $end\n$upscope $end\n$enddefinitions $end";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub ns: u64,
    pub scl: Logic,
    pub sda: Logic,
}
#[derive(Clone, Debug)]
pub struct Capture {
    samples: VecDeque<Sample>,
    before: usize,
    after: usize,
    trigger: Option<u64>,
    pub truncated: bool,
    read_only: bool,
}
impl Capture {
    pub fn new(before: usize, after: usize) -> Result<Self, &'static str> {
        if before == 0 || after == 0 || before.saturating_add(after) > 65_536 {
            return Err("invalid edge budget");
        }
        Ok(Self {
            samples: VecDeque::new(),
            before,
            after,
            trigger: None,
            truncated: false,
            read_only: false,
        })
    }
    pub fn observe(&mut self, ns: u64, scl: &Circuit, sda: &Circuit) -> Result<(), &'static str> {
        use lince_kernel::Stepping;
        if ns != scl.now() || ns != sda.now() {
            return Err("receivers have different timestamps");
        }
        self.push(Sample {
            ns,
            scl: scl.receiver(),
            sda: sda.receiver(),
        })
    }
    pub fn push(&mut self, s: Sample) -> Result<(), &'static str> {
        if self.read_only {
            return Err("reopened capture is read-only");
        }
        if self.truncated {
            return Ok(());
        }
        if let Some(prev) = self.samples.back() {
            if s.ns < prev.ns {
                return Err("edge time went backwards");
            }
            if (s.scl, s.sda) == (prev.scl, prev.sda) {
                return Ok(());
            }
            if self.trigger.is_none()
                && prev.scl == High
                && s.scl == High
                && prev.sda == High
                && s.sda == Low
            {
                self.trigger = Some(s.ns);
            }
        }
        if self.trigger.is_none() {
            if self.samples.len() == self.before {
                self.samples.pop_front();
            }
        } else if self.after == 0 {
            self.truncated = true;
            return Ok(());
        } else {
            self.after -= 1;
        }
        self.samples.push_back(s);
        Ok(())
    }
    pub fn samples(&self) -> impl Iterator<Item = Sample> + '_ {
        self.samples.iter().copied()
    }
    /// Read the two-channel, 1 ns VCD profile produced by this recorder. Every
    /// timestamp carries both settled lines. Missing coverage is never filled in.
    pub fn read_vcd(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("VCD byte limit");
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "invalid VCD text")?;
        let body = text
            .strip_prefix(HEADER)
            .and_then(|s| s.strip_prefix('\n'))
            .ok_or("unsupported VCD signals or timebase")?;
        let (truncated, body) = body
            .strip_prefix("$comment capture truncated $end\n")
            .map_or((false, body), |s| (true, s));
        let mut lines = body.lines();
        let mut samples = VecDeque::<Sample>::new();
        let value =
            |line: Option<&str>, signal: char| match line.and_then(|l| l.strip_suffix(signal)) {
                Some("1") => Ok(High),
                Some("0") => Ok(Low),
                Some("x") => Ok(Logic::X),
                Some("z") => Ok(Logic::Z),
                _ => Err("invalid or missing channel"),
            };
        while let Some(time) = lines.next() {
            if samples.len() == 65536 {
                return Err("VCD edge limit");
            }
            let ns = time
                .strip_prefix('#')
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or("invalid edge time")?;
            if samples.back().is_some_and(|s| ns < s.ns) {
                return Err("VCD time went backwards");
            }
            samples.push_back(Sample {
                ns,
                scl: value(lines.next(), 'c')?,
                sda: value(lines.next(), 'd')?,
            });
        }
        Ok(Self {
            samples,
            before: 0,
            after: 0,
            trigger: None,
            truncated,
            read_only: true,
        })
    }
    pub fn write_vcd(&self, mut w: impl Write) -> io::Result<()> {
        writeln!(w, "{HEADER}")?;
        if self.truncated {
            writeln!(w, "$comment capture truncated $end")?;
        }
        for s in &self.samples {
            let bit = |v| match v {
                High => '1',
                Low => '0',
                Logic::X => 'x',
                Logic::Z => 'z',
            };
            writeln!(w, "#{}\n{}c\n{}d", s.ns, bit(s.scl), bit(s.sda))?;
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Start,
    Address { address: u8, read: bool, ack: bool },
    Byte { value: u8, ack: bool },
    Stop,
    Unknown,
    Incomplete,
}
pub fn decode(samples: impl IntoIterator<Item = Sample>) -> Vec<(u64, Event)> {
    let mut events = Vec::new();
    let (mut previous, mut active, mut address, mut bits, mut value, mut last) =
        (None::<Sample>, false, true, 0, 0u8, 0);
    for s in samples {
        last = s.ns;
        if !matches!(s.scl, Low | High) || !matches!(s.sda, Low | High) {
            if !matches!(events.last(), Some((_, Event::Unknown))) {
                events.push((s.ns, Event::Unknown));
            }
            active = false;
            previous = None;
            continue;
        }
        if let Some(p) = previous {
            if s.scl == High && p.scl == High && p.sda != s.sda {
                if s.sda == Low {
                    if active && (bits > 1 || address) {
                        events.push((s.ns, Event::Incomplete));
                    }
                    events.push((s.ns, Event::Start));
                    active = true;
                    address = true;
                    bits = 0;
                    value = 0;
                } else if active {
                    if bits > 1 || address {
                        events.push((s.ns, Event::Incomplete));
                    }
                    events.push((s.ns, Event::Stop));
                    active = false;
                }
            } else if active && p.scl == Low && s.scl == High {
                if bits == 8 {
                    let ack = s.sda == Low;
                    events.push((
                        s.ns,
                        if address {
                            Event::Address {
                                address: value >> 1,
                                read: value & 1 != 0,
                                ack,
                            }
                        } else {
                            Event::Byte { value, ack }
                        },
                    ));
                    address = false;
                    bits = 0;
                    value = 0;
                } else {
                    value = (value << 1) | u8::from(s.sda == High);
                    bits += 1;
                }
            }
        }
        previous = Some(s);
    }
    if active {
        events.push((last, Event::Incomplete));
    }
    events
}

#[cfg(test)]
mod archive_tests {
    use super::*;
    #[test]
    fn archive_preserves_subclock_edges_and_refuses_truncation_inside_a_sample() {
        let mut c = Capture::new(2, 2).unwrap();
        for (ns, scl, sda) in [
            (0, High, High),
            (2, High, Low),
            (2, Low, Low),
            (3, High, Low),
        ] {
            c.push(Sample { ns, scl, sda }).unwrap();
        }
        assert!(c.truncated);
        let mut out = Vec::new();
        c.write_vcd(&mut out).unwrap();
        let archived = Capture::read_vcd(&out).unwrap();
        assert!(archived.truncated);
        assert_eq!(
            archived.samples().collect::<Vec<_>>(),
            c.samples().collect::<Vec<_>>()
        );
        assert!(Capture::read_vcd(&out[..out.len() - 3]).is_err());
    }
}
