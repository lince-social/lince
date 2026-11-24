//! The rings between the Stage, Content and Dynamics, made in one call (design: `05n` §2), and
//! what Content needs to write GPU memory.

use crate::dynamics::{DynCmd, DynEvent, PoseSnapshot};
use crate::event::{FreeMsg, UiEvent};
use crate::gpu::{FontInstGpu, GlyphInfo, Style};
use crate::mapped::{BlockGrant, TableWriter};
use crate::sync::{LossySender, Receiver, Sender, Wake, lossy_ring, mailbox};
use crate::txn::Txn;
use crate::watchdog::Heartbeat;
use std::sync::Arc;

/// Capacity of Stage → Content (`05n` §2).
pub const UI_RING: usize = 4096;
/// Capacity of Content → Stage, in transactions.
pub const TXN_RING: usize = 64;
/// Capacity of the free ring.
pub const FREE_RING: usize = 4096;
/// Capacity of the command and event rings with Dynamics.
pub const DYN_RING: usize = 64;
/// Snapshots in flight from Dynamics, and in its return ring.
pub const SNAPSHOT_RING: usize = 8;
pub const SNAPSHOT_RETURN: usize = 16;

/// The Stage's ends of the rings with Content and Dynamics. The Stage blocks in `epoll` on
/// `wake`'s eventfd.
#[derive(Debug)]
pub struct StageEnds {
    pub wake: Arc<Wake>,
    pub txn_rx: Receiver<Box<Txn>>,
    pub ui_tx: Sender<UiEvent>,
    pub free_tx: Sender<FreeMsg>,
    pub snap_rx: Receiver<Box<PoseSnapshot>>,
    pub snap_ret: Sender<Box<PoseSnapshot>>,
    pub dyn_cmd: Sender<DynCmd>,
    pub dyn_evt: Receiver<DynEvent>,
    /// Content's heartbeat, for the Stage's watchdog.
    pub content_heartbeat: Arc<Heartbeat>,
}

/// Content's ends. Content parks on `wake` (bound to Content's thread when it first arms) and
/// runs in turns: drain `free_rx`, drain `ui_rx`, push one transaction (02a §1.2).
#[derive(Debug)]
pub struct ContentEnds {
    pub wake: Arc<Wake>,
    pub ui_rx: Receiver<UiEvent>,
    pub free_rx: Receiver<FreeMsg>,
    pub txn_tx: Sender<Box<Txn>>,
    /// Content's heartbeat, read by the Stage's watchdog: `begin` at the start of a turn,
    /// `end` before parking.
    pub heartbeat: Arc<Heartbeat>,
}

/// Dynamics' ends. Snapshots go through a ring that never spills: when the Stage does not
/// consume (nothing shows this world), `try_send` hands the snapshot back and the tick is dropped.
#[derive(Debug)]
pub struct DynamicsEnds {
    pub wake: Arc<Wake>,
    pub cmd_rx: Receiver<DynCmd>,
    pub evt_tx: Sender<DynEvent>,
    pub snap_tx: LossySender<Box<PoseSnapshot>>,
    /// Snapshot buffers the Stage is done with, for reuse.
    pub snap_ret: Receiver<Box<PoseSnapshot>>,
}

/// Creates every ring between the three threads, with an eventfd wake for the Stage and parked
/// wakes for Content and Dynamics. The ends can then be moved to their threads in any order.
pub fn channels() -> std::io::Result<(StageEnds, ContentEnds, DynamicsEnds)> {
    let stage_wake = Wake::eventfd()?;
    let content_wake = Wake::parked();
    let dyn_wake = Wake::parked();
    let (ui_tx, ui_rx) = mailbox::<UiEvent>(UI_RING, Some(content_wake.clone()));
    let (free_tx, free_rx) = mailbox::<FreeMsg>(FREE_RING, None);
    let (txn_tx, txn_rx) = mailbox::<Box<Txn>>(TXN_RING, Some(stage_wake.clone()));
    let (dyn_cmd, cmd_rx) = mailbox::<DynCmd>(DYN_RING, Some(dyn_wake.clone()));
    let (evt_tx, dyn_evt) = mailbox::<DynEvent>(DYN_RING, Some(stage_wake.clone()));
    // Snapshots do not wake the Stage: it samples them when it composes, and its clock keeps
    // composing while a world is awake. Leaving rest is announced by `DynEvent::Awake`.
    let (snap_tx, snap_rx) = lossy_ring::<Box<PoseSnapshot>>(SNAPSHOT_RING, None);
    let (snap_ret, snap_ret_rx) = mailbox::<Box<PoseSnapshot>>(SNAPSHOT_RETURN, None);
    let heartbeat = Heartbeat::new("content");
    Ok((
        StageEnds { wake: stage_wake, txn_rx, ui_tx, free_tx, snap_rx, snap_ret, dyn_cmd, dyn_evt, content_heartbeat: heartbeat.clone() },
        ContentEnds { wake: content_wake, ui_rx, free_rx, txn_tx, heartbeat },
        DynamicsEnds { wake: dyn_wake, cmd_rx, evt_tx, snap_tx, snap_ret: snap_ret_rx },
    ))
}

/// What Content needs from the Stage's GPU layer to write GPU memory: its first arena block and
/// its parts of the append-only tables (style ids from `slots::STAGE_STYLES` up; all font
/// instances and glyph slots). Made by the Stage at start-up; moved to Content's thread.
#[derive(Debug)]
pub struct ContentGrants {
    pub block_index: u16,
    pub block: BlockGrant,
    pub styles: TableWriter<Style>,
    pub font_insts: TableWriter<FontInstGpu>,
    pub glyph_info: TableWriter<GlyphInfo>,
}
