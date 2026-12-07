//! The physics thread (`02f` §12.2 "Step loop", `05g` §1, `05n`).
//!
//! ```text
//! loop:
//!    flush outgoing spills; drain the command rings (Stage's, then Content's), routing each
//!    command to its world
//!    for every awake world, in id order, when its next tick is due:
//!        apply its commands, then step — at most two catch-up steps per wake, one while its
//!        steps take longer than half a tick (D-53); beyond that the world runs slower than
//!        real time (Y1: the step never changes size)
//!    publish one snapshot of every body that changed, all worlds, ascending rows
//!    send the events; run batches in slices of 8 steps while the next tick is not due
//!    sleep until the next tick; or, with every world at rest, park (Y3: no work, no timer)
//! ```
//!
//! All worlds step on one 120 Hz grid, so one snapshot carries every awake world at one time.
//! Snapshots go through `lince_wire`'s exchange slot: a snapshot the Stage has not taken when
//! the next is ready is taken back and merged into it, so nothing that moved is lost and the
//! settled snapshot always arrives (DECISIONS.md D-04).

#[cfg(feature = "measure")]
use crate::world::Restart;
use crate::world::{Outbox, Tuning, World, WorldCmd};
use lince_wire::{
    AreaId, BatchId, DynCmd, DynContentEvent, DynEvent, Pose, Row, TICK_NS, Vel, WorldId,
    WorldSettings,
};
use lince_wire::{
    DynamicsEnds, Receiver, Sender, SnapshotPublisher, SnapshotReader, ThreadStats, Wake, mailbox,
    merge_unread, now_ns, snapshot_slot,
};
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Steps of batch work between two looks at the command rings ("checking its Demand every 8
/// ticks", `02f` §12.2).
const BATCH_SLICE: u32 = 8;
/// Batch work stops this long before the next tick is due.
const BATCH_MARGIN_NS: u64 = 1_000_000;
/// While an event waits for room in a full ring, look again this often.
const RETRY_NS: u64 = 20_000_000;

/// The thread's ends of its rings.
pub struct Links {
    pub wake: Arc<Wake>,
    /// Command rings, drained in this order every turn.
    pub sources: Vec<Receiver<DynCmd>>,
    pub stage: Option<Sender<DynEvent>>,
    pub content: Option<Sender<DynContentEvent>>,
    pub snapshots: SnapshotPublisher,
    pub stats: Option<Arc<ThreadStats>>,
}

impl std::fmt::Debug for Links {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Links")
            .field("sources", &self.sources.len())
            .finish_non_exhaustive()
    }
}

impl Links {
    /// The rings of `lince_wire::channels()`.
    pub fn from_wire(ends: DynamicsEnds) -> Links {
        Links {
            wake: ends.wake,
            sources: vec![ends.cmd_rx, ends.content_rx],
            stage: Some(ends.evt_tx),
            content: Some(ends.content_tx),
            snapshots: ends.snapshots,
            stats: None,
        }
    }
}

/// Capacity of the rings [`local_links`] makes.
pub const LOCAL_RING: usize = 1024;

/// The far ends of [`local_links`].
#[derive(Debug)]
pub struct LocalEnds {
    pub cmd: Sender<DynCmd>,
    pub stage: Receiver<DynEvent>,
    pub content: Receiver<DynContentEvent>,
    pub snapshots: SnapshotReader,
}

/// One command ring and the outgoing rings, made here: for tests and tools.
pub fn local_links() -> (Links, LocalEnds) {
    let wake = Wake::parked();
    let (cmd, rx) = mailbox(LOCAL_RING, Some(wake.clone()));
    let (stage_tx, stage) = mailbox(LOCAL_RING, None);
    let (content_tx, content) = mailbox(LOCAL_RING, None);
    let (publisher, snapshots) = snapshot_slot();
    (
        Links {
            wake,
            sources: vec![rx],
            stage: Some(stage_tx),
            content: Some(content_tx),
            snapshots: publisher,
            stats: None,
        },
        LocalEnds {
            cmd,
            stage,
            content,
            snapshots,
        },
    )
}

/// Options of the thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Config {
    /// Keep every world's `(tick, command)` log, returned in the report.
    pub record_log: bool,
    /// Other values than the defaults for every world ([`Tuning`]), for benches. A replay of
    /// such a run must set the same tuning.
    pub tuning: Option<Tuning>,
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
    /// Snapshots taken back unread and merged into the next.
    pub reclaimed: u64,
    /// Ticks skipped because the thread fell further behind than its catch-up steps (two, or one
    /// while steps take longer than half a tick: D-53).
    pub late_ticks: u64,
    #[cfg(feature = "measure")]
    pub step_ns_total: u64,
    #[cfg(feature = "measure")]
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
    std::thread::Builder::new()
        .name("dynamics".into())
        .spawn(move || run(config, links))
        .expect("spawn the dynamics thread")
}

struct Slot {
    world: World,
    settings: WorldSettings,
    inbox: Vec<WorldCmd>,
    awake: bool,
    next_t: u64,
    label: u64,
    /// How long its last step took, ns (D-53).
    last_step_ns: u64,
    #[cfg(feature = "measure")]
    trace: SlotTrace,
}

#[cfg(feature = "measure")]
/// What a world did since its last trace line (`LINCE_DYNAMICS_TRACE`).
#[derive(Default)]
struct SlotTrace {
    steps: u64,
    step_ns: u64,
    step_ns_max: u64,
    /// The longest application of one tick's commands.
    apply_ns_max: u64,
    late: u64,
    commands: Vec<(&'static str, u32)>,
    restarts: [u64; Restart::COUNT],
    /// Wall time it last left rest.
    woke_ns: u64,
}

#[cfg(feature = "measure")]
impl SlotTrace {
    fn command(&mut self, kind: &'static str) {
        match self.commands.iter_mut().find(|c| c.0 == kind) {
            Some(c) => c.1 += 1,
            None => self.commands.push((kind, 1)),
        }
    }

    /// One line: what the world did since the last line.
    fn line(&mut self, id: WorldId, world: &World, now_ns: u64, base: u64, what: &str) {
        let restarts = world.restarts();
        let mut causes = String::new();
        for r in Restart::ALL {
            let n = restarts[r as usize] - self.restarts[r as usize];
            if n > 0 {
                causes.push_str(&format!(" {}={n}", r.name()));
            }
        }
        let mut cmds = String::new();
        for (k, n) in &self.commands {
            cmds.push_str(&format!(" {k}={n}"));
        }
        let heats: Vec<String> = world
            .heats()
            .map(|(a, h, n)| format!("{a}:{h:.3}/{n}"))
            .collect();
        let seen = world.seen().map_or(String::new(), |s| {
            format!(
                " deep={} deepest={:.1} fastest={:.1} restless={}",
                s.deep, s.deepest, s.fastest, s.restless
            )
        });
        eprintln!(
            "dynamics-trace world={id} {what} wall={:.2}s since-wake={:.2}s tick={} sim={:.2}s steps={} step-mean={:.3}ms step-max={:.3}ms apply-max={:.3}ms late={} heat=[{}] awake={} contacts={}{seen} restarts:{} commands:{}",
            now_ns.saturating_sub(base) as f64 / 1e9,
            now_ns.saturating_sub(self.woke_ns) as f64 / 1e9,
            world.tick(),
            world.tick() as f64 * TICK_NS as f64 / 1e9,
            self.steps,
            if self.steps > 0 {
                self.step_ns as f64 / self.steps as f64 / 1e6
            } else {
                0.0
            },
            self.step_ns_max as f64 / 1e6,
            self.apply_ns_max as f64 / 1e6,
            self.late,
            heats.join(" "),
            world.stats().awake,
            world.contact_count(),
            if causes.is_empty() { " none" } else { &causes },
            if cmds.is_empty() {
                " none".to_string()
            } else {
                cmds
            },
        );
        self.steps = 0;
        self.step_ns = 0;
        self.step_ns_max = 0;
        self.apply_ns_max = 0;
        self.late = 0;
        self.commands.clear();
        self.restarts = restarts;
    }
}

struct Router {
    worlds: BTreeMap<WorldId, Slot>,
    row_world: FxHashMap<Row, WorldId>,
    area_world: FxHashMap<AreaId, WorldId>,
    batch_world: FxHashMap<BatchId, WorldId>,
    record_log: bool,
    tuning: Option<Tuning>,
    /// Influence reports asked of a row no world holds a body at: answered with no lines, so
    /// every `DynCmd::Explain` gets its `DynContentEvent::Influence`.
    unexplained: Vec<(Row, u32)>,
    /// The Area whose own forces every snapshot carries (`DynCmd::Watch`), and whether it changed
    /// since the last snapshot published.
    watch: Option<AreaId>,
    watch_changed: bool,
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
            DynCmd::Wake => self
                .worlds
                .values_mut()
                .for_each(|s| s.inbox.push(WorldCmd::Wake)),
            DynCmd::Settle => self
                .worlds
                .values_mut()
                .for_each(|s| s.inbox.push(WorldCmd::Settle)),
            DynCmd::Hold { row, target } => self.by_row(row, WorldCmd::Hold { row, target }),
            DynCmd::Release { row } => self.by_row(
                row,
                WorldCmd::Release {
                    row,
                    vel: None,
                    cancel: false,
                },
            ),
            DynCmd::Cancel { row } => self.by_row(
                row,
                WorldCmd::Release {
                    row,
                    vel: None,
                    cancel: true,
                },
            ),
            DynCmd::World { world, settings } => match self.worlds.get_mut(&world) {
                Some(s) => s.inbox.push(WorldCmd::Settings(settings)),
                None => {
                    let mut w = World::new(world, settings.clone());
                    w.record_log(self.record_log);
                    if let Some(t) = self.tuning {
                        w.set_tuning(t);
                    }
                    self.worlds.insert(
                        world,
                        Slot {
                            world: w,
                            settings,
                            inbox: Vec::new(),
                            awake: false,
                            next_t: 0,
                            label: 0,
                            last_step_ns: 0,
                            #[cfg(feature = "measure")]
                            trace: SlotTrace::default(),
                        },
                    );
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
            DynCmd::SetCardPlane {
                world,
                area,
                frame,
                spec,
            } => {
                if self.worlds.contains_key(&world) {
                    self.area_world.insert(area, world);
                    self.push(Some(world), WorldCmd::SetCardPlane { area, frame, spec });
                }
            }
            DynCmd::RemoveArea { area } => {
                let w = self.area_world.remove(&area);
                self.push(w, WorldCmd::RemoveArea { area });
            }
            DynCmd::PlanarDrop { world, drop } => {
                self.push(Some(world), WorldCmd::PlanarDrop(drop))
            }
            DynCmd::SetRules { world, area, rules } => {
                self.push(Some(world), WorldCmd::SetRules { area, rules })
            }
            DynCmd::SetLinks { world, links } => {
                self.push(Some(world), WorldCmd::SetLinks { links })
            }
            DynCmd::SettleBatch {
                world,
                batch,
                bodies,
                ticks,
            } => {
                if self.worlds.contains_key(&world) {
                    self.batch_world.insert(batch, world);
                    for (row, _) in &bodies {
                        self.row_world.insert(*row, world);
                    }
                    self.push(
                        Some(world),
                        WorldCmd::SettleBatch {
                            batch,
                            bodies,
                            ticks,
                        },
                    );
                }
            }
            DynCmd::CancelBatch { batch } => {
                let w = self.batch_world.remove(&batch);
                self.push(w, WorldCmd::CancelBatch { batch });
            }
            DynCmd::Explain { row, query } => match self
                .row_world
                .get(&row)
                .copied()
                .filter(|w| self.worlds.contains_key(w))
            {
                Some(w) => self.push(Some(w), WorldCmd::Explain { row, query }),
                None => self.unexplained.push((row, query)),
            },
            DynCmd::Receipt {
                world,
                record,
                accepted,
            } => self.push(Some(world), WorldCmd::Receipt { record, accepted }),
            DynCmd::Resume { area } => {
                let w = self.area_world.get(&area).copied();
                self.push(w, WorldCmd::Resume { area });
            }
            DynCmd::SetStatic { world, id, shape } => {
                self.push(Some(world), WorldCmd::SetStatic { id, shape })
            }
            DynCmd::Watch { area } => {
                self.watch = area;
                self.watch_changed = true;
                let w = area.and_then(|a| self.area_world.get(&a).copied());
                self.push(w, WorldCmd::Wake);
            }
            _ => {}
        }
        false
    }
}

/// How many steps a late wake takes (D-53): two catch up after a wake delayed by a moment; but
/// while a world's steps take longer than half a tick catching up cannot keep the grid, and one
/// step per wake publishes a snapshot after every step — the same simulated time, twice the
/// poses for the Stage to sample.
fn catch_up_steps(last_step_ns: u64) -> u64 {
    if last_step_ns > TICK_NS / 2 { 1 } else { 2 }
}

/// The next point of the 120 Hz grid at or after `t`.
fn grid_at_or_after(base: u64, t: u64) -> u64 {
    let k = t.saturating_sub(base).div_ceil(TICK_NS);
    base + k * TICK_NS
}

fn run(config: Config, mut links: Links) -> Report {
    if let Some(s) = &links.stats {
        s.register();
    }
    let mut report = Report::default();
    let mut r = Router {
        worlds: BTreeMap::new(),
        row_world: FxHashMap::default(),
        area_world: FxHashMap::default(),
        batch_world: FxHashMap::default(),
        record_log: config.record_log,
        tuning: config.tuning,
        unexplained: Vec::new(),
        watch: None,
        watch_changed: false,
    };
    let mut sent_forces: Vec<(Row, [f32; 2])> = Vec::new();
    let mut out = Outbox::default();
    let mut rows: Vec<(Row, Pose, Vel)> = Vec::new();
    let mut scratch: Vec<(Row, Pose, Vel)> = Vec::new();
    let mut removed: Vec<Row> = Vec::new();
    let base = now_ns();
    let mut grid_tick: u64 = 0;
    let mut resting = true;
    #[cfg(feature = "measure")]
    let trace = std::env::var_os("LINCE_DYNAMICS_TRACE").is_some_and(|v| !v.is_empty() && v != "0");
    #[cfg(feature = "measure")]
    let mut trace_next = 0u64;
    loop {
        if let Some(t) = &mut links.stage {
            t.flush();
        }
        if let Some(t) = &mut links.content {
            t.flush();
        }
        let mut stop = false;
        for rx in &mut links.sources {
            while let Some(c) = rx.recv() {
                stop |= r.route(c);
            }
        }
        if stop {
            break;
        }
        for (row, query) in r.unexplained.drain(..) {
            out.content.push(DynContentEvent::Influence {
                row,
                query,
                lines: Box::default(),
            });
        }

        let now = now_ns();
        let mut stepped = false;
        let mut label = 0;
        for (id, slot) in r.worlds.iter_mut() {
            #[cfg(not(feature = "measure"))]
            let _ = id;
            if !slot.world.settings().physics {
                for cmd in slot.inbox.drain(..) {
                    #[cfg(feature = "measure")]
                    if trace {
                        slot.trace.command(cmd.kind());
                    }
                    if let WorldCmd::RemoveBody { row } = cmd {
                        removed.push(row);
                    }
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
                #[cfg(feature = "measure")]
                {
                    slot.trace.woke_ns = now;
                }
            }
            if !slot.awake || now < slot.next_t {
                continue;
            }
            let due = (now - slot.next_t) / TICK_NS + 1;
            let catch = catch_up_steps(slot.last_step_ns);
            for i in 0..due.min(catch) {
                if i == 0 {
                    #[cfg(feature = "measure")]
                    let a0 = now_ns();
                    for cmd in slot.inbox.drain(..) {
                        #[cfg(feature = "measure")]
                        if trace {
                            slot.trace.command(cmd.kind());
                        }
                        if let WorldCmd::RemoveBody { row } = cmd {
                            removed.push(row);
                        }
                        slot.world.apply(cmd, &mut out);
                    }
                    #[cfg(feature = "measure")]
                    {
                        slot.trace.apply_ns_max = slot.trace.apply_ns_max.max(now_ns() - a0);
                    }
                }
                let t0 = now_ns();
                slot.world.step(&mut out);
                let dt = now_ns() - t0;
                slot.last_step_ns = dt;
                report.steps += 1;
                #[cfg(feature = "measure")]
                {
                    report.step_ns_total += dt;
                    report.step_ns_max = report.step_ns_max.max(dt);
                    slot.trace.steps += 1;
                    slot.trace.step_ns += dt;
                    slot.trace.step_ns_max = slot.trace.step_ns_max.max(dt);
                }
                slot.label = slot.next_t;
                slot.next_t += TICK_NS;
            }
            if due > catch {
                report.late_ticks += due - catch;
                #[cfg(feature = "measure")]
                {
                    slot.trace.late += due - catch;
                }
                slot.next_t = grid_at_or_after(base, now + 1);
            }
            stepped = true;
            label = label.max(slot.label);
            if slot.world.at_rest() && slot.inbox.is_empty() {
                slot.awake = false;
                #[cfg(feature = "measure")]
                if trace {
                    slot.trace.line(*id, &slot.world, now_ns(), base, "rest");
                }
            }
        }
        #[cfg(feature = "measure")]
        if trace && now >= trace_next {
            for (id, slot) in r.worlds.iter_mut() {
                if slot.awake {
                    slot.trace.line(*id, &slot.world, now, base, "awake");
                }
            }
            trace_next = now + 1_000_000_000;
        }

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
            std::mem::swap(&mut snap.poses, &mut rows);
            if let Some(unread) = links.snapshots.reclaim_unread() {
                report.reclaimed += 1;
                let rw = &r.row_world;
                merge_unread(
                    &mut snap.poses,
                    &unread.poses,
                    |row| rw.contains_key(&row),
                    &mut scratch,
                );
                links.snapshots.recycle(unread);
            }
            grid_tick = grid_tick.max(label.saturating_sub(base) / TICK_NS);
            snap.tick = grid_tick;
            snap.t_ns = label;
            snap.settled = settled;
            snap.forces.clear();
            if let Some(a) = r.watch
                && let Some(slot) = r.area_world.get(&a).and_then(|w| r.worlds.get(w))
            {
                slot.world.area_forces(a, &mut snap.forces);
            }
            let forces_new = std::mem::take(&mut r.watch_changed) || snap.forces != sent_forces;
            if forces_new {
                sent_forces.clone_from(&snap.forces);
            }
            let leaving_rest = resting && !settled;
            let entering_rest = !resting && settled;
            if settled && resting && snap.poses.is_empty() && !forces_new {
                links.snapshots.recycle(snap);
            } else {
                links.snapshots.publish(snap);
                report.snapshots += 1;
                resting = settled;
                if leaving_rest {
                    out.stage.insert(0, DynEvent::Awake);
                }
                if entering_rest {
                    // After the settled snapshot is published: the Stage that hears this finds it.
                    out.stage.push(DynEvent::Settled);
                }
            }
            if !removed.is_empty() {
                out.stage.push(DynEvent::Removed {
                    rows: std::mem::take(&mut removed).into(),
                });
            }
        }
        for e in out.stage.drain(..) {
            if let Some(t) = &mut links.stage {
                t.send(e);
            }
        }
        for e in out.content.drain(..) {
            if let Some(t) = &mut links.content {
                t.send(e);
            }
        }
        if let Some(s) = &links.stats {
            s.worked();
        }

        loop {
            if !r.worlds.values().any(|s| s.world.has_batches())
                || links.sources.iter().any(|rx| !rx.is_empty())
            {
                break;
            }
            let next_due = r
                .worlds
                .values()
                .filter(|s| s.awake)
                .map(|s| s.next_t)
                .min();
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

        let next_due = r
            .worlds
            .values()
            .filter(|s| s.awake)
            .map(|s| s.next_t)
            .min();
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
                if links.sources.iter().all(|rx| rx.is_empty()) {
                    let spilled = links.stage.as_ref().is_some_and(|t| t.spilled() > 0)
                        || links.content.as_ref().is_some_and(|t| t.spilled() > 0);
                    if spilled {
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
            report.logs.push(WorldLog {
                world: *id,
                settings: slot.settings.clone(),
                log: slot.world.take_log(),
                final_tick: slot.world.tick(),
            });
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
    fn a_late_wake_catches_up_two_steps_unless_steps_run_long() {
        assert_eq!(catch_up_steps(0), 2);
        assert_eq!(catch_up_steps(TICK_NS / 4), 2);
        assert_eq!(
            catch_up_steps(TICK_NS / 2 + 1),
            1,
            "a step longer than half a tick"
        );
        assert_eq!(catch_up_steps(3 * TICK_NS), 1);
    }

    #[test]
    fn the_grid() {
        assert_eq!(grid_at_or_after(1_000, 1_000), 1_000);
        assert_eq!(grid_at_or_after(1_000, 1_001), 1_000 + TICK_NS);
        assert_eq!(
            grid_at_or_after(1_000, 1_000 + 3 * TICK_NS),
            1_000 + 3 * TICK_NS
        );
    }
}
