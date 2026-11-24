//! The physics thread (`02f` §12.2 "Step loop", `05g` §1, `05n`).
//!
//! ```text
//! loop:
//!    flush outgoing spills; drain the command rings, routing each command to its world
//!    for every awake world, in id order, when its next tick is due:
//!        apply its commands, then step — at most two catch-up steps per wake; beyond that the
//!        world runs slower than real time (Y1: the step never changes size)
//!    publish one snapshot of every body that changed, all worlds, ascending rows
//!    send the events; run batches in slices of 8 steps while the next tick is not due
//!    sleep until the next tick; or, with every world at rest, park (Y3: no work, no timer)
//! ```
//!
//! All worlds step on one 120 Hz grid, so one snapshot carries every awake world at one time:
//! that is what `lince_wire::PoseSnapshot` (no world field) describes. A snapshot that could not
//! be handed over is merged into the next, so nothing that moved is lost and the settled
//! snapshot always arrives (DECISIONS.md D-04).

use crate::contract::{AreaId, BatchId, DynCmd, DynContentEvent, DynEvent, Pose, PoseSnapshot, Row, TICK_NS, Vel, WorldId, WorldSettings};
use crate::ring::{SnapshotPublisher, SnapshotReader, merge_unread, snapshot_ring};
use crate::world::{Outbox, World, WorldCmd};
use lince_wire::{DynamicsEnds, LossySender, Receiver, Sender, ThreadStats, Wake, mailbox, now_ns};
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Steps of batch work between two looks at the command rings ("checking its Demand every 8
/// ticks", `02f` §12.2).
const BATCH_SLICE: u32 = 8;
/// Batch work stops this long before the next tick is due.
const BATCH_MARGIN_NS: u64 = 1_000_000;
/// While a snapshot waits for room in a lossy ring, look again this often.
const RETRY_NS: u64 = 50_000_000;

/// Where snapshots go: wire's lossy ring today, or the exchange slot proposed in [`crate::ring`].
pub trait SnapshotOut: Send {
    /// An empty buffer, recycled when possible.
    fn buffer(&mut self) -> Box<PoseSnapshot>;
    /// The previous snapshot, if the reader has not taken it (exchange) or it could not be sent
    /// (lossy): the next snapshot merges its rows.
    fn reclaim(&mut self) -> Option<Box<PoseSnapshot>>;
    /// Hands a snapshot over. `false`: kept back, to be merged into the next.
    fn publish(&mut self, s: Box<PoseSnapshot>) -> bool;
    fn recycle(&mut self, s: Box<PoseSnapshot>);
    /// A snapshot waits to be delivered.
    fn pending(&self) -> bool;
}

/// Snapshots through `lince_wire`'s lossy ring and its return ring.
pub struct WireSnapshots {
    tx: LossySender<Box<PoseSnapshot>>,
    ret: Receiver<Box<PoseSnapshot>>,
    #[expect(clippy::vec_box, reason = "snapshots travel between threads as boxes and are recycled as such")]
    pool: Vec<Box<PoseSnapshot>>,
    pending: Option<Box<PoseSnapshot>>,
}

impl WireSnapshots {
    pub fn new(tx: LossySender<Box<PoseSnapshot>>, ret: Receiver<Box<PoseSnapshot>>) -> WireSnapshots {
        WireSnapshots { tx, ret, pool: Vec::new(), pending: None }
    }
}

impl SnapshotOut for WireSnapshots {
    fn buffer(&mut self) -> Box<PoseSnapshot> {
        while let Some(b) = self.ret.recv() {
            self.recycle(b);
        }
        let mut b = self.pool.pop().unwrap_or_default();
        b.poses.clear();
        b.settled = false;
        b
    }

    fn reclaim(&mut self) -> Option<Box<PoseSnapshot>> {
        self.pending.take()
    }

    fn publish(&mut self, s: Box<PoseSnapshot>) -> bool {
        match self.tx.try_send(s) {
            Ok(()) => true,
            Err(s) => {
                self.pending = Some(s);
                false
            }
        }
    }

    fn recycle(&mut self, s: Box<PoseSnapshot>) {
        if self.pool.len() < 8 {
            self.pool.push(s);
        }
    }

    fn pending(&self) -> bool {
        self.pending.is_some()
    }
}

impl SnapshotOut for SnapshotPublisher {
    fn buffer(&mut self) -> Box<PoseSnapshot> {
        SnapshotPublisher::buffer(self)
    }

    fn reclaim(&mut self) -> Option<Box<PoseSnapshot>> {
        self.reclaim_unread()
    }

    fn publish(&mut self, s: Box<PoseSnapshot>) -> bool {
        SnapshotPublisher::publish(self, s);
        true
    }

    fn recycle(&mut self, s: Box<PoseSnapshot>) {
        SnapshotPublisher::recycle(self, s);
    }

    fn pending(&self) -> bool {
        false
    }
}

/// A ring of commands into the thread.
#[derive(Debug)]
pub enum CmdSource {
    /// `lince_wire::DynCmd`, as the Stage sends it today.
    Wire(Receiver<lince_wire::DynCmd>),
    /// The full vocabulary of [`DynCmd`] (stand-in until wire carries it).
    Local(Receiver<DynCmd>),
}

/// The thread's ends of its rings.
pub struct Links {
    pub wake: Arc<Wake>,
    pub sources: Vec<CmdSource>,
    /// Events wire can carry go here.
    pub stage_wire: Option<Sender<lince_wire::DynEvent>>,
    /// Events wire cannot carry yet go here; with no wire sender, every event does.
    pub stage_local: Option<Sender<DynEvent>>,
    pub content: Option<Sender<DynContentEvent>>,
    pub snapshots: Box<dyn SnapshotOut>,
    pub stats: Option<Arc<ThreadStats>>,
}

impl std::fmt::Debug for Links {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Links").field("sources", &self.sources.len()).finish_non_exhaustive()
    }
}

/// Capacity of the stand-in rings.
pub const LOCAL_RING: usize = 1024;

impl Links {
    /// The rings of `lince_wire::channels()` as they are today.
    pub fn from_wire(ends: DynamicsEnds) -> Links {
        Links {
            wake: ends.wake,
            sources: vec![CmdSource::Wire(ends.cmd_rx)],
            stage_wire: Some(ends.evt_tx),
            stage_local: None,
            content: None,
            snapshots: Box::new(WireSnapshots::new(ends.snap_tx, ends.snap_ret)),
            stats: None,
        }
    }

    /// A ring for the commands wire does not carry yet, woken like the others.
    pub fn add_command_ring(&mut self) -> Sender<DynCmd> {
        let (tx, rx) = mailbox(LOCAL_RING, Some(self.wake.clone()));
        self.sources.push(CmdSource::Local(rx));
        tx
    }

    /// A ring for the events to the Stage wire does not carry yet.
    pub fn add_stage_ring(&mut self, wake: Option<Arc<Wake>>) -> Receiver<DynEvent> {
        let (tx, rx) = mailbox(LOCAL_RING, wake);
        self.stage_local = Some(tx);
        rx
    }

    /// The ring to Content (proposed).
    pub fn add_content_ring(&mut self, wake: Option<Arc<Wake>>) -> Receiver<DynContentEvent> {
        let (tx, rx) = mailbox(LOCAL_RING, wake);
        self.content = Some(tx);
        rx
    }
}

/// The far ends of [`local_links`].
#[derive(Debug)]
pub struct LocalEnds {
    pub cmd: Sender<DynCmd>,
    pub stage: Receiver<DynEvent>,
    pub content: Receiver<DynContentEvent>,
    pub snapshots: SnapshotReader,
}

/// Every ring local, snapshots through the exchange slot: for tests and tools.
pub fn local_links() -> (Links, LocalEnds) {
    let wake = Wake::parked();
    let (cmd, rx) = mailbox(LOCAL_RING, Some(wake.clone()));
    let (stage_tx, stage) = mailbox(LOCAL_RING, None);
    let (content_tx, content) = mailbox(LOCAL_RING, None);
    let (publisher, snapshots) = snapshot_ring();
    (
        Links {
            wake,
            sources: vec![CmdSource::Local(rx)],
            stage_wire: None,
            stage_local: Some(stage_tx),
            content: Some(content_tx),
            snapshots: Box::new(publisher),
            stats: None,
        },
        LocalEnds { cmd, stage, content, snapshots },
    )
}

/// Options of the thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Config {
    /// Keep every world's `(tick, command)` log, returned in the report.
    pub record_log: bool,
}

/// A world's replay log.
#[derive(Clone, Debug)]
pub struct WorldLog {
    pub world: WorldId,
    pub settings: WorldSettings,
    pub log: Vec<(u64, WorldCmd)>,
    /// The world's tick when the thread stopped.
    pub final_tick: u64,
}

/// A world's id, tick and every body's pose and velocity, ascending rows.
pub type FinalPoses = (WorldId, u64, Vec<(Row, Pose, Vel)>);

/// What the thread returns when it stops.
#[derive(Debug, Default)]
pub struct Report {
    /// World steps taken.
    pub steps: u64,
    pub snapshots: u64,
    /// Snapshots kept back because the ring was full, then merged into the next.
    pub undelivered: u64,
    /// Snapshots taken back unread and merged into the next.
    pub reclaimed: u64,
    /// Ticks skipped because the thread fell more than two steps behind.
    pub late_ticks: u64,
    pub step_ns_total: u64,
    pub step_ns_max: u64,
    /// Returns from parking.
    pub wakes: u64,
    /// With [`Config::record_log`].
    pub logs: Vec<WorldLog>,
    /// Every body of every world when the thread stopped.
    pub final_poses: Vec<FinalPoses>,
}

/// Starts the thread.
pub fn spawn(config: Config, links: Links) -> std::thread::JoinHandle<Report> {
    std::thread::Builder::new().name("dynamics".into()).spawn(move || run(config, links)).expect("spawn the dynamics thread")
}

struct Slot {
    world: World,
    settings: WorldSettings,
    inbox: Vec<WorldCmd>,
    awake: bool,
    next_t: u64,
    label: u64,
}

struct Router {
    worlds: BTreeMap<WorldId, Slot>,
    row_world: FxHashMap<Row, WorldId>,
    area_world: FxHashMap<AreaId, WorldId>,
    batch_world: FxHashMap<BatchId, WorldId>,
    record_log: bool,
}

impl Router {
    fn push(&mut self, world: Option<WorldId>, cmd: WorldCmd) {
        if let Some(s) = world.and_then(|w| self.worlds.get_mut(&w)) {
            s.inbox.push(cmd);
        }
    }

    fn by_row(&mut self, row: Row, cmd: WorldCmd) {
        let w = self.row_world.get(&row).copied();
        self.push(w, cmd);
    }

    /// Routes one command. Returns `true` for `Stop`.
    fn route(&mut self, cmd: DynCmd) -> bool {
        match cmd {
            DynCmd::Stop => return true,
            DynCmd::Wake => self.worlds.values_mut().for_each(|s| s.inbox.push(WorldCmd::Wake)),
            DynCmd::Settle => self.worlds.values_mut().for_each(|s| s.inbox.push(WorldCmd::Settle)),
            DynCmd::Hold { row, target } => self.by_row(row, WorldCmd::Hold { row, target }),
            DynCmd::Release { row } => self.by_row(row, WorldCmd::Release { row, vel: None, cancel: false }),
            DynCmd::Cancel { row } => self.by_row(row, WorldCmd::Release { row, vel: None, cancel: true }),
            DynCmd::World { world, settings } => match self.worlds.get_mut(&world) {
                Some(s) => s.inbox.push(WorldCmd::Settings(settings)),
                None => {
                    let mut w = World::new(world, settings.clone());
                    w.record_log(self.record_log);
                    self.worlds.insert(world, Slot { world: w, settings, inbox: Vec::new(), awake: false, next_t: 0, label: 0 });
                }
            },
            DynCmd::DropWorld { world } => {
                self.worlds.remove(&world);
                self.row_world.retain(|_, w| *w != world);
                self.area_world.retain(|_, w| *w != world);
                self.batch_world.retain(|_, w| *w != world);
            }
            DynCmd::AddBody { world, row, body } => {
                if self.worlds.contains_key(&world) {
                    self.row_world.insert(row, world);
                    self.push(Some(world), WorldCmd::AddBody { row, spec: body });
                }
            }
            DynCmd::RemoveBody { row } => {
                let w = self.row_world.remove(&row);
                self.push(w, WorldCmd::RemoveBody { row });
            }
            DynCmd::Resize { row, size } => self.by_row(row, WorldCmd::Resize { row, size }),
            DynCmd::Move { row, pose } => self.by_row(row, WorldCmd::Move { row, pose }),
            DynCmd::SetBody { row, change } => self.by_row(row, WorldCmd::SetBody { row, change }),
            DynCmd::SetArea { world, area, spec } => {
                if self.worlds.contains_key(&world) {
                    self.area_world.insert(area, world);
                    self.push(Some(world), WorldCmd::SetArea { area, spec });
                }
            }
            DynCmd::RemoveArea { area } => {
                let w = self.area_world.remove(&area);
                self.push(w, WorldCmd::RemoveArea { area });
            }
            DynCmd::SetRules { world, area, rules } => self.push(Some(world), WorldCmd::SetRules { area, rules }),
            DynCmd::SetLinks { world, links } => self.push(Some(world), WorldCmd::SetLinks { links }),
            DynCmd::SettleBatch { world, batch, bodies, ticks } => {
                if self.worlds.contains_key(&world) {
                    self.batch_world.insert(batch, world);
                    for (row, _) in &bodies {
                        self.row_world.insert(*row, world);
                    }
                    self.push(Some(world), WorldCmd::SettleBatch { batch, bodies, ticks });
                }
            }
            DynCmd::CancelBatch { batch } => {
                let w = self.batch_world.remove(&batch);
                self.push(w, WorldCmd::CancelBatch { batch });
            }
            DynCmd::Explain { row, query } => self.by_row(row, WorldCmd::Explain { row, query }),
            DynCmd::Receipt { world, record, accepted } => self.push(Some(world), WorldCmd::Receipt { record, accepted }),
            DynCmd::Resume { area } => {
                let w = self.area_world.get(&area).copied();
                self.push(w, WorldCmd::Resume { area });
            }
        }
        false
    }
}

fn source_empty(s: &CmdSource) -> bool {
    match s {
        CmdSource::Wire(rx) => rx.is_empty(),
        CmdSource::Local(rx) => rx.is_empty(),
    }
}

/// The next point of the 120 Hz grid at or after `t`.
fn grid_at_or_after(base: u64, t: u64) -> u64 {
    let k = t.saturating_sub(base).div_ceil(TICK_NS);
    base + k * TICK_NS
}

fn send_events(links: &mut Links, out: &mut Outbox) {
    for e in out.stage.drain(..) {
        match (&mut links.stage_wire, e.to_wire()) {
            (Some(w), Some(we)) => w.send(we),
            _ => {
                if let Some(l) = &mut links.stage_local {
                    l.send(e);
                }
            }
        }
    }
    for e in out.content.drain(..) {
        if let Some(c) = &mut links.content {
            c.send(e);
        }
    }
}

fn run(config: Config, mut links: Links) -> Report {
    if let Some(s) = &links.stats {
        s.register();
    }
    let mut report = Report::default();
    let mut r = Router { worlds: BTreeMap::new(), row_world: FxHashMap::default(), area_world: FxHashMap::default(), batch_world: FxHashMap::default(), record_log: config.record_log };
    let mut out = Outbox::default();
    let mut rows: Vec<(Row, Pose, Vel)> = Vec::new();
    let mut scratch: Vec<(Row, Pose, Vel)> = Vec::new();
    let base = now_ns();
    let mut grid_tick: u64 = 0;
    let mut resting = true;
    loop {
        if let Some(t) = &mut links.stage_wire {
            t.flush();
        }
        if let Some(t) = &mut links.stage_local {
            t.flush();
        }
        if let Some(t) = &mut links.content {
            t.flush();
        }
        // Commands, in ring order.
        let mut stop = false;
        for src in &mut links.sources {
            loop {
                let cmd = match src {
                    CmdSource::Wire(rx) => match rx.recv() {
                        Some(c) => DynCmd::from_wire(c),
                        None => break,
                    },
                    CmdSource::Local(rx) => match rx.recv() {
                        Some(c) => Some(c),
                        None => break,
                    },
                };
                if let Some(c) = cmd {
                    stop |= r.route(c);
                }
            }
        }
        if stop {
            break;
        }

        // Worlds.
        let now = now_ns();
        let mut stepped = false;
        let mut label = 0;
        for slot in r.worlds.values_mut() {
            if !slot.world.settings().physics {
                // No stepping: commands apply at once; membership follows moves.
                for cmd in slot.inbox.drain(..) {
                    slot.world.apply(cmd, &mut out);
                }
                slot.world.settle_commands();
                scratch.clear();
                slot.world.drain_changed(&mut scratch);
                slot.awake = false;
                continue;
            }
            if !slot.awake && !slot.inbox.is_empty() {
                slot.awake = true;
                slot.next_t = grid_at_or_after(base, now);
            }
            if !slot.awake || now < slot.next_t {
                continue;
            }
            let due = (now - slot.next_t) / TICK_NS + 1;
            for i in 0..due.min(2) {
                if i == 0 {
                    for cmd in slot.inbox.drain(..) {
                        slot.world.apply(cmd, &mut out);
                    }
                }
                let t0 = now_ns();
                slot.world.step(&mut out);
                let dt = now_ns() - t0;
                report.steps += 1;
                report.step_ns_total += dt;
                report.step_ns_max = report.step_ns_max.max(dt);
                slot.label = slot.next_t;
                slot.next_t += TICK_NS;
            }
            if due > 2 {
                report.late_ticks += due - 2;
                slot.next_t = grid_at_or_after(base, now + 1);
            }
            stepped = true;
            label = label.max(slot.label);
            if slot.world.at_rest() && slot.inbox.is_empty() {
                slot.awake = false;
            }
        }

        // One snapshot of everything that changed.
        if stepped {
            let settled = r.worlds.values().all(|s| !s.awake);
            rows.clear();
            for slot in r.worlds.values_mut() {
                if slot.world.settings().physics {
                    slot.world.drain_changed(&mut rows);
                }
            }
            rows.sort_unstable_by_key(|e| e.0);
            let mut snap = links.snapshots.buffer();
            // The buffer's own (empty) vector becomes the next tick's collection buffer.
            std::mem::swap(&mut snap.poses, &mut rows);
            if let Some(unread) = links.snapshots.reclaim() {
                report.reclaimed += 1;
                let rw = &r.row_world;
                merge_unread(&mut snap.poses, &unread.poses, |row| rw.contains_key(&row), &mut scratch);
                links.snapshots.recycle(unread);
            }
            grid_tick = grid_tick.max(label.saturating_sub(base) / TICK_NS);
            snap.tick = grid_tick;
            snap.t_ns = label;
            snap.settled = settled;
            let leaving_rest = resting && !settled;
            if settled && resting && snap.poses.is_empty() {
                // Nothing changed and nothing moves: the reader already has the final state.
                links.snapshots.recycle(snap);
            } else {
                if links.snapshots.publish(snap) {
                    report.snapshots += 1;
                } else {
                    report.undelivered += 1;
                }
                resting = settled;
                if leaving_rest {
                    out.stage.insert(0, DynEvent::Awake);
                }
            }
        } else if links.snapshots.pending()
            && let Some(s) = links.snapshots.reclaim()
            && links.snapshots.publish(s)
        {
            // The kept-back snapshot found room.
            report.snapshots += 1;
        }
        send_events(&mut links, &mut out);
        if let Some(s) = &links.stats {
            s.worked();
        }

        // Batches, in slices of 8 steps, while the next tick is not due and no command waits.
        loop {
            if !r.worlds.values().any(|s| s.world.has_batches()) || links.sources.iter().any(|s| !source_empty(s)) {
                break;
            }
            let next_due = r.worlds.values().filter(|s| s.awake).map(|s| s.next_t).min();
            if next_due.is_some_and(|t| now_ns() + BATCH_MARGIN_NS >= t) {
                break;
            }
            for slot in r.worlds.values_mut() {
                if slot.world.has_batches() {
                    for batch in slot.world.run_batches(BATCH_SLICE) {
                        slot.inbox.push(WorldCmd::ApplyBatch { batch });
                        if !slot.awake {
                            slot.awake = true;
                            slot.next_t = grid_at_or_after(base, now_ns());
                        }
                    }
                }
            }
        }

        // Sleep.
        let next_due = r.worlds.values().filter(|s| s.awake).map(|s| s.next_t).min();
        let batches_left = r.worlds.values().any(|s| s.world.has_batches());
        match next_due {
            Some(t) => {
                let now = now_ns();
                if t > now {
                    std::thread::sleep(Duration::from_nanos(t - now));
                }
            }
            None if batches_left => {}
            None => {
                links.wake.arm();
                let empty = links.sources.iter().all(source_empty);
                let spilled = links.stage_wire.as_ref().is_some_and(|t| t.spilled() > 0)
                    || links.stage_local.as_ref().is_some_and(|t| t.spilled() > 0)
                    || links.content.as_ref().is_some_and(|t| t.spilled() > 0);
                if empty {
                    if links.snapshots.pending() || spilled {
                        std::thread::park_timeout(Duration::from_nanos(RETRY_NS));
                    } else {
                        std::thread::park();
                    }
                    report.wakes += 1;
                    if let Some(s) = &links.stats {
                        s.woke();
                    }
                }
                links.wake.disarm();
            }
        }
    }

    for (id, slot) in r.worlds.iter_mut() {
        let mut poses = Vec::new();
        slot.world.all_poses(&mut poses);
        report.final_poses.push((*id, slot.world.tick(), poses));
        if config.record_log {
            report.logs.push(WorldLog { world: *id, settings: slot.settings.clone(), log: slot.world.take_log(), final_tick: slot.world.tick() });
        }
    }
    report
}

/// Rebuilds a world from its log: the commands at their ticks, a step between ticks (Y2).
pub fn replay(log: &WorldLog) -> World {
    let mut w = World::new(log.world, log.settings.clone());
    let mut out = Outbox::default();
    let mut i = 0;
    loop {
        while i < log.log.len() && log.log[i].0 == w.tick() {
            w.apply(log.log[i].1.clone(), &mut out);
            i += 1;
        }
        if w.tick() >= log.final_tick {
            break;
        }
        w.step(&mut out);
        out.clear();
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid() {
        assert_eq!(grid_at_or_after(1_000, 1_000), 1_000);
        assert_eq!(grid_at_or_after(1_000, 1_001), 1_000 + TICK_NS);
        assert_eq!(grid_at_or_after(1_000, 1_000 + 3 * TICK_NS), 1_000 + 3 * TICK_NS);
    }
}
