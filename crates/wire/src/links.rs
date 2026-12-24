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

pub const UI_RING: usize = 4096;
pub const TXN_RING: usize = 64;
pub const FREE_RING: usize = 4096;
pub const DYN_RING: usize = 64;
pub const DYN_CONTENT_RING: usize = 1024;

#[derive(Debug)]
pub struct StageEnds {
    pub wake: Arc<Wake>,
    pub txn_rx: Receiver<Box<Txn>>,
    pub ui_tx: Sender<UiEvent>,
    pub free_tx: Sender<FreeMsg>,
    pub snapshots: SnapshotReader,
    pub dyn_cmd: Sender<DynCmd>,
    pub dyn_evt: Receiver<DynEvent>,
    pub content_heartbeat: Arc<Heartbeat>,
}

#[derive(Debug)]
pub struct ContentEnds {
    pub wake: Arc<Wake>,
    pub ui_rx: Receiver<UiEvent>,
    pub free_rx: Receiver<FreeMsg>,
    pub txn_tx: Sender<Box<Txn>>,
    pub dyn_rx: Receiver<DynContentEvent>,
    pub dyn_tx: Sender<DynCmd>,
    pub heartbeat: Arc<Heartbeat>,
}

#[derive(Debug)]
pub struct DynamicsEnds {
    pub wake: Arc<Wake>,
    pub cmd_rx: Receiver<DynCmd>,
    pub content_rx: Receiver<DynCmd>,
    pub evt_tx: Sender<DynEvent>,
    pub content_tx: Sender<DynContentEvent>,
    pub snapshots: SnapshotPublisher,
}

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

#[derive(Debug)]
pub struct ContentGrants {
    pub block_index: u16,
    pub block: BlockGrant,
    pub styles: TableWriter<Style>,
    pub font_insts: TableWriter<FontInstGpu>,
    pub glyph_info: TableWriter<GlyphInfo>,
}
