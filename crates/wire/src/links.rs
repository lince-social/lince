//! The rings between the Stage, Content and Dynamics, made in one call (design: `05n` §2), and
//! what Content needs to write GPU memory.

use crate::dynamics::{DynCmd, DynContentEvent, DynEvent};
use crate::event::{FreeMsg, UiEvent};
use crate::gpu::{FontInstGpu, GlyphInfo, Style};
use crate::mapped::{BlockGrant, TableWriter};
use crate::sync::{
    Receiver, Sender, SnapshotPublisher, SnapshotReader, Wake, mailbox, snapshot_slot,
};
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
/// Capacity of Dynamics → Content (the triggers' decisions) and Content → Dynamics (rules,
/// receipts, selectors, links, batches).
pub const DYN_CONTENT_RING: usize = 1024;

/// The Stage's ends of the rings with Content and Dynamics. The Stage blocks in `epoll` on
/// `wake`'s eventfd.
#[derive(Debug)]
pub struct StageEnds {
    pub wake: Arc<Wake>,
    pub txn_rx: Receiver<Box<Txn>>,
    pub ui_tx: Sender<UiEvent>,
    pub free_tx: Sender<FreeMsg>,
    /// The newest pose snapshot; give the previous one back when done with it.
    pub snapshots: SnapshotReader,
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
    /// The triggers' decisions, influence reports and the fate of batches, from Dynamics.
    pub dyn_rx: Receiver<DynContentEvent>,
    /// Commands to Dynamics that are Content's to give: rules, receipts, Area selectors, links,
    /// batches.
    pub dyn_tx: Sender<DynCmd>,
    /// Content's heartbeat, read by the Stage's watchdog: `begin` at the start of a turn,
    /// `end` before parking.
    pub heartbeat: Arc<Heartbeat>,
}

/// Dynamics' ends. Snapshots go through an exchange slot that always holds the newest: merge
/// what `reclaim_unread` returns into the next one, so a reader that skipped one loses nothing.
#[derive(Debug)]
pub struct DynamicsEnds {
    pub wake: Arc<Wake>,
    /// Commands from the Stage.
    pub cmd_rx: Receiver<DynCmd>,
    /// Commands from Content (same vocabulary, Content's part of it).
    pub content_rx: Receiver<DynCmd>,
    pub evt_tx: Sender<DynEvent>,
    /// To Content: Record writes the triggers decide, pauses, influence reports, batches.
    pub content_tx: Sender<DynContentEvent>,
    pub snapshots: SnapshotPublisher,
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
    let (dyn_tx, content_rx) = mailbox::<DynCmd>(DYN_CONTENT_RING, Some(dyn_wake.clone()));
    let (content_tx, dyn_rx) =
        mailbox::<DynContentEvent>(DYN_CONTENT_RING, Some(content_wake.clone()));
    let (publisher, reader) = snapshot_slot();
    let heartbeat = Heartbeat::new("content");
    Ok((
        StageEnds {
            wake: stage_wake,
            txn_rx,
            ui_tx,
            free_tx,
            snapshots: reader,
            dyn_cmd,
            dyn_evt,
            content_heartbeat: heartbeat.clone(),
        },
        ContentEnds {
            wake: content_wake,
            ui_rx,
            free_rx,
            txn_tx,
            dyn_rx,
            dyn_tx,
            heartbeat,
        },
        DynamicsEnds {
            wake: dyn_wake,
            cmd_rx,
            content_rx,
            evt_tx,
            content_tx,
            snapshots: publisher,
        },
    ))
}

/// What Content needs from the Stage's GPU layer to write GPU memory: its first arena block and
/// its parts of the append-only tables (style ids from `slots::STAGE_STYLES` up; 248 of the 256
/// font instances and the first 16,384 glyph slots — the Stage keeps the rest for the titles it
/// draws itself, render's DR-63). Made by the Stage at start-up; moved to Content's thread.
#[derive(Debug)]
pub struct ContentGrants {
    pub block_index: u16,
    pub block: BlockGrant,
    pub styles: TableWriter<Style>,
    pub font_insts: TableWriter<FontInstGpu>,
    pub glyph_info: TableWriter<GlyphInfo>,
}
