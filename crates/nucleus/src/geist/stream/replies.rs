//! One correlation ledger per output. This is a live object only. It keeps
//! identifiers and deadlines, never partial transcripts or frame payloads.
use super::Interval;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Output {
    pub stream: String,
    pub port: String,
    #[serde(with = "super::super::graph::counter")]
    #[schemars(with = "String")]
    pub generation: u64,
    #[serde(with = "super::super::graph::counter")]
    #[schemars(with = "String")]
    pub calibration: u64,
    #[serde(with = "super::super::graph::counter")]
    #[schemars(with = "String")]
    pub epoch: u64,
}

/// Input sequence range [first, after). Several decisions may be made on
/// the same range, or one decision on many intervals. Decision IDs increase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Correlation {
    #[serde(with = "super::super::graph::counter")]
    #[schemars(with = "String")]
    pub decision: u64,
    #[serde(with = "super::super::graph::counter")]
    #[schemars(with = "String")]
    pub first: u64,
    #[serde(with = "super::super::graph::counter")]
    #[schemars(with = "String")]
    pub after: u64,
    pub captured: Interval,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Progress {
    Partial { ordinal: u32 },
    Final,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Emission {
    pub output: Output,
    #[serde(with = "super::super::graph::counter")]
    #[schemars(with = "String")]
    pub sequence: u64,
    pub correlation: Correlation,
    pub status: Progress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminal { End, Cancelled, Failed }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition { DisplayOnly, Complete, Unavailable }

struct Pending {
    correlation: Correlation,
    until: u64,
    ordinal: u32,
}

pub struct Replies {
    output: Output,
    capacity: usize,
    last: u64,
    issued: u64,
    pending: BTreeMap<u64, Pending>,
    terminal: Option<Terminal>,
}

impl Replies {
    pub fn new(output: Output, capacity: usize) -> Result<Self, String> {
        if !(1..=4096).contains(&capacity) || output.generation == 0 || output.epoch == 0
            || [&output.stream, &output.port].iter()
                .any(|name| name.is_empty() || name.len() > 256 || name.contains(char::is_control))
        {
            return Err("Invalid output reservation".into());
        }
        Ok(Self {
            output, capacity, last: 0, issued: 0,
            pending: BTreeMap::new(), terminal: None,
        })
    }

    pub fn begin(&mut self, correlation: Correlation, now: u64, until: u64) -> Result<(), String> {
        self.expire(now);
        if self.terminal.is_some() || self.pending.len() >= self.capacity || now >= until
            || correlation.decision <= self.issued || correlation.first >= correlation.after
            || !correlation.captured.current(self.output.epoch, now, u64::MAX, u64::MAX, true)
        {
            return Err("Refused duplicate, future or over-budget decision".into());
        }
        self.issued = correlation.decision;
        self.pending.insert(correlation.decision, Pending { correlation, until, ordinal: 0 });
        Ok(())
    }

    /// The host validates any payload and correlation before handing a
    /// complete result to an action group. A partial is display-only.
    pub fn receive(&mut self, reply: &Emission, now: u64) -> Result<Disposition, String> {
        self.expire(now);
        if self.terminal.is_some() || self.output != reply.output || reply.sequence <= self.last {
            return Err("Replaced stream or duplicate reply".into());
        }
        let id = reply.correlation.decision;
        let pending = self.pending.get_mut(&id).ok_or("Expired or terminal decision")?;
        if pending.correlation != reply.correlation
            || !reply.correlation.captured.current(self.output.epoch, now, u64::MAX, u64::MAX, true)
        {
            return Err("Wrong input correlation".into());
        }
        let result = match reply.status {
            Progress::Partial { ordinal } => {
                if pending.ordinal.checked_add(1) != Some(ordinal) {
                    return Err("Missing or repeated partial".into());
                }
                pending.ordinal = ordinal;
                Disposition::DisplayOnly
            }
            Progress::Final => {
                self.pending.remove(&id);
                Disposition::Complete
            }
            Progress::Failed | Progress::Cancelled => {
                self.pending.remove(&id);
                Disposition::Unavailable
            }
        };
        self.last = reply.sequence;
        Ok(result)
    }

    pub fn expire(&mut self, now: u64) -> usize {
        let before = self.pending.len();
        self.pending.retain(|_, entry| entry.until > now);
        before - self.pending.len()
    }

    pub fn close(&mut self, why: Terminal) -> Result<usize, String> {
        if self.terminal.is_some() { return Err("Stream already ended".into()); }
        self.terminal = Some(why);
        let abandoned = self.pending.len();
        self.pending.clear();
        Ok(abandoned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correlated_partial_cannot_release_an_action_or_invent_a_final() {
        let output = Output {
            stream: "utterances".into(), generation: 3, calibration: 4, epoch: 2, port: "score".into(),
        };
        let mut ledger = Replies::new(output.clone(), 2).unwrap();
        let captured = Interval { epoch: 2, start_ns: 5, end_ns: 10, uncertainty_ns: 1 };
        let correlation = Correlation { decision: 1, first: 4, after: 6, captured };
        assert!(ledger.begin(correlation, 10, 20).is_err());
        ledger.begin(correlation, 11, 20).unwrap();
        let mut r = Emission { output, sequence: 1, correlation, status: Progress::Partial { ordinal: 1 } };
        assert_eq!(ledger.receive(&r, 12).unwrap(), Disposition::DisplayOnly);
        assert!(ledger.receive(&r, 12).is_err());
        r.sequence = 2;
        assert!(ledger.receive(&r, 12).is_err());
        r.status = Progress::Final;
        r.output.generation += 1;
        assert!(ledger.receive(&r, 12).is_err());
        r.output.generation -= 1;
        assert_eq!(ledger.receive(&r, 12).unwrap(), Disposition::Complete);
        r.sequence = 3;
        assert!(ledger.receive(&r, 13).is_err());
        r.correlation.decision = 2;
        ledger.begin(r.correlation, 13, 20).unwrap();
        assert!(ledger.receive(&r, 20).is_err());
        r.correlation.decision = 3;
        ledger.begin(r.correlation, 20, 21).unwrap();
        assert_eq!(ledger.close(Terminal::Cancelled), Ok(1));
        assert!(ledger.receive(&r, 20).is_err());
        assert!(ledger.close(Terminal::End).is_err());
    }
}
