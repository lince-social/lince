//! The Cell's side of one revisioned consumer.

use std::{collections::VecDeque, ops::Range};

use serde::{Deserialize, Serialize};

use super::{Delta, Demand, ResultSet, Snapshot, diff};

/// The most changes a consumer may have outstanding (sent, not acknowledged).
pub const BACKLOG_CHANGES: usize = 8;
/// The most bytes a consumer may have outstanding.
pub const BACKLOG_BYTES: usize = 64 * 1024;

/// A message a [`Feed`] produced for its consumer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Output {
    Snapshot(Snapshot),
    Delta(Delta),
}

impl Output {
    /// The revision the consumer holds after applying the message.
    pub fn revision(&self) -> u64 {
        match self {
            Self::Snapshot(snapshot) => snapshot.revision,
            Self::Delta(delta) => delta.revision,
        }
    }
}

/// What the consumer holds once it has applied everything sent: the result it
/// was computed from, the positions held in full, and the demand they were sent
/// under.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    pub(crate) set: ResultSet,
    pub(crate) window: Range<u32>,
    pub(crate) demand: Demand,
}

/// One consumer of a live query, on the Cell's side.
///
/// [`Feed::offer`] turns the newest result into the consumer's next message:
/// a snapshot first (and after [`Feed::resync`]), then deltas from what the
/// consumer holds. Nothing is produced while the demand is paused. At most
/// [`BACKLOG_CHANGES`] messages or [`BACKLOG_BYTES`] may be outstanding; past
/// that the feed is lagging and produces nothing, and once acknowledgements
/// bring the backlog to half the bound, the next offer is one catch-up delta
/// covering everything since. Deltas always chain: each one's base is the
/// previous message's revision, so a skipped intermediate state never leaves a
/// gap.
#[derive(Clone, Debug)]
pub struct Feed {
    demand: Demand,
    held: Option<Held>,
    revision: u64,
    outstanding: VecDeque<(u64, usize)>,
    outstanding_bytes: usize,
    lagging: bool,
    resync: bool,
}

impl Feed {
    pub fn new(demand: Demand) -> Self {
        Self {
            demand,
            held: None,
            revision: 0,
            outstanding: VecDeque::new(),
            outstanding_bytes: 0,
            lagging: false,
            resync: false,
        }
    }

    pub fn demand(&self) -> &Demand {
        &self.demand
    }

    /// The revision of the last message produced, zero before the first.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_live(&self) -> bool {
        self.demand.live
    }

    /// Reports whether the feed stopped sending because its backlog is full.
    pub fn is_lagging(&self) -> bool {
        self.lagging
    }

    /// Reports whether the feed would send a newer result now: live, and
    /// either owing a snapshot or under the backlog bound.
    pub fn is_open(&self) -> bool {
        self.demand.live && (self.owes_snapshot() || !self.full())
    }

    /// Reports whether the next message is a snapshot.
    pub fn owes_snapshot(&self) -> bool {
        self.held.is_none() || self.resync
    }

    /// The number of messages sent and not yet acknowledged.
    pub fn outstanding(&self) -> usize {
        self.outstanding.len()
    }

    fn full(&self) -> bool {
        self.outstanding.len() >= BACKLOG_CHANGES || self.outstanding_bytes >= BACKLOG_BYTES
    }

    /// Produces the consumer's next message for the newest result, if it has
    /// one and the feed may send it.
    pub fn offer(&mut self, current: &ResultSet) -> Option<Output> {
        if !self.demand.live {
            return None;
        }
        if self.owes_snapshot() {
            let revision = self.revision + 1;
            let (snapshot, bytes) = snapshot(current, &self.demand, revision);
            self.outstanding.clear();
            self.outstanding_bytes = 0;
            self.sent(revision, bytes, current, snapshot.window.clone());
            self.resync = false;
            return Some(Output::Snapshot(snapshot));
        }
        if self.full() {
            self.lagging = true;
            return None;
        }
        let held = self.held.as_ref()?;
        let window = self.demand.window_of(current.len() as u32);
        if held.window == window && held.demand == self.demand && held.set.same(current) {
            return None;
        }
        let revision = self.revision + 1;
        let (delta, bytes) = diff::delta(held, current, &self.demand, self.revision, revision);
        if delta.is_empty() && delta.window == held.window {
            self.held = Some(Held {
                set: current.clone(),
                window,
                demand: self.demand.clone(),
            });
            return None;
        }
        self.sent(revision, bytes, current, window);
        Some(Output::Delta(delta))
    }

    fn sent(&mut self, revision: u64, bytes: usize, current: &ResultSet, window: Range<u32>) {
        self.revision = revision;
        self.outstanding.push_back((revision, bytes));
        self.outstanding_bytes += bytes;
        self.lagging = false;
        self.held = Some(Held {
            set: current.clone(),
            window,
            demand: self.demand.clone(),
        });
    }

    /// Records that the consumer applied everything through `revision`.
    /// Returns `true` when a lagging feed may now send its catch-up.
    pub fn acknowledge(&mut self, revision: u64) -> bool {
        while let Some((sent, bytes)) = self.outstanding.front().copied() {
            if sent > revision {
                break;
            }
            self.outstanding.pop_front();
            self.outstanding_bytes -= bytes;
        }
        self.lagging
            && self.demand.live
            && self.outstanding.len() <= BACKLOG_CHANGES / 2
            && self.outstanding_bytes <= BACKLOG_BYTES / 2
    }

    /// Changes the demand. Returns `true` when the consumer is live and the
    /// next offer may have something new for it.
    pub fn set_demand(&mut self, demand: Demand) -> bool {
        if demand == self.demand {
            return false;
        }
        self.demand = demand;
        self.demand.live
    }

    /// Makes the next message a snapshot, as when the consumer found a gap.
    pub fn resync(&mut self) {
        self.resync = true;
    }
}

fn snapshot(set: &ResultSet, demand: &Demand, revision: u64) -> (Snapshot, usize) {
    let total = set.len() as u32;
    let window = demand.window_of(total);
    let mut bytes = 32 + 8 * set.len();
    let rows = (window.start as usize..window.end as usize)
        .map(|position| {
            bytes += set.row_size(position, demand);
            set.row(position, demand)
        })
        .collect();
    if let Some(groups) = set.groups() {
        bytes += groups.size();
    }
    (
        Snapshot {
            revision,
            total,
            keys: set.keys().clone(),
            window,
            rows,
            groups: set.groups().cloned(),
        },
        bytes,
    )
}
