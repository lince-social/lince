use super::{ActionRequest, GeometrySnapshot, HostEvent, OutputId};
use std::{
    num::NonZeroUsize,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{Receiver, SendError, SyncSender, sync_channel},
    },
};

pub struct PresentedFrame<T> {
    pub output: OutputId,
    pub geometry_revision: u64,
    pub image: T,
}

pub struct LatestSender<T> {
    slot: Weak<Mutex<Option<T>>>,
}

pub struct LatestReceiver<T> {
    slot: Arc<Mutex<Option<T>>>,
}

pub fn latest_channel<T>() -> (LatestSender<T>, LatestReceiver<T>) {
    let slot = Arc::new(Mutex::new(None));
    (
        LatestSender {
            slot: Arc::downgrade(&slot),
        },
        LatestReceiver { slot },
    )
}

impl<T> LatestSender<T> {
    pub fn publish(&self, value: T) -> Result<Option<T>, SendError<T>> {
        let Some(slot) = self.slot.upgrade() else {
            return Err(SendError(value));
        };
        Ok(slot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .replace(value))
    }
}

impl<T> LatestReceiver<T> {
    pub fn take(&self) -> Option<T> {
        self.slot
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }
}

pub struct HostBridge {
    pub events: SyncSender<HostEvent>,
    pub actions: Receiver<ActionRequest>,
    pub geometry: LatestSender<GeometrySnapshot>,
}

pub struct PresentationBridge {
    pub events: Receiver<HostEvent>,
    pub actions: SyncSender<ActionRequest>,
    pub geometry: LatestReceiver<GeometrySnapshot>,
}

pub fn bridge(capacity: NonZeroUsize) -> (HostBridge, PresentationBridge) {
    let (event_tx, event_rx) = sync_channel(capacity.get());
    let (action_tx, action_rx) = sync_channel(capacity.get());
    let (geometry_tx, geometry_rx) = latest_channel();
    (
        HostBridge {
            events: event_tx,
            actions: action_rx,
            geometry: geometry_tx,
        },
        PresentationBridge {
            events: event_rx,
            actions: action_tx,
            geometry: geometry_rx,
        },
    )
}

#[cfg(test)]
mod tests;
