//! The window's clipboard on its parent's seat. Wayland needs the serial of a
//! real user input on this connection. Keep the offer live while focus moves to
//! the browser. Only an explicit paste reads data from another application.

use super::{SeatReader, SeatState};
use crate::host::ClipboardEvent;
use crate::shell::clipboard::{PASTE_LIMIT, PIPE_IDLE, PIPE_TOTAL, TEXT_MIMES, read_within};
use crate::sync::Wake;
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::{Arc, mpsc};
use wayland_client::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source,
};
use wayland_client::{Connection, Dispatch, QueueHandle};

type Offer = (wl_data_offer::WlDataOffer, Vec<Box<str>>);

pub(super) struct Clipboard {
    pub(super) manager: Option<wl_data_device_manager::WlDataDeviceManager>,
    device: Option<wl_data_device::WlDataDevice>,
    pub(super) serial: Option<u32>,
    source: Option<wl_data_source::WlDataSource>,
    pending: Option<Offer>,
    selection: Option<wl_data_offer::WlDataOffer>,
    events: VecDeque<ClipboardEvent>,
    reads: mpsc::Receiver<ClipboardEvent>,
    sender: mpsc::Sender<ClipboardEvent>,
    wake: Arc<Wake>,
}

impl Clipboard {
    pub(super) fn new() -> std::io::Result<Self> {
        let (sender, reads) = mpsc::channel();
        Ok(Self {
            manager: None,
            device: None,
            serial: None,
            source: None,
            pending: None,
            selection: None,
            events: VecDeque::new(),
            reads,
            sender,
            wake: Wake::eventfd_always()?,
        })
    }

    pub(super) fn bind(
        &mut self,
        seat: &wayland_client::protocol::wl_seat::WlSeat,
        qh: &QueueHandle<SeatState>,
    ) {
        if self.device.is_none()
            && let Some(manager) = &self.manager
        {
            self.device = Some(manager.get_data_device(seat, qh, ()));
        }
    }

    pub(super) fn queued(&self) -> usize {
        self.events.len()
    }
}

impl SeatReader {
    pub(in crate::host) fn clipboard_fd(&self) -> Option<BorrowedFd<'_>> {
        self.state.clipboard.wake.fd()
    }

    pub(in crate::host) fn clipboard_event(&mut self) -> Option<ClipboardEvent> {
        let c = &mut self.state.clipboard;
        c.events.pop_front().or_else(|| c.reads.try_recv().ok())
    }

    pub(in crate::host) fn drain_clipboard_wake(&self) {
        self.state.clipboard.wake.drain();
    }

    pub(in crate::host) fn offer_clipboard(&mut self, id: u32, mimes: &[Box<str>]) {
        let c = &mut self.state.clipboard;
        let (Some(device), Some(manager), Some(serial)) = (&c.device, &c.manager, c.serial) else {
            return;
        };
        if let Some(previous) = c.source.take() {
            previous.destroy();
        }
        if !mimes.is_empty() {
            let source = manager.create_data_source(&self.qh, id);
            for mime in mimes {
                source.offer(mime.to_string());
            }
            // Content offers UTF-8. Some clients request only plain text or
            // the XWayland spelling of the same encoding.
            if mimes.iter().any(|s| s.eq_ignore_ascii_case(TEXT_MIMES[0])) {
                for alias in &TEXT_MIMES[1..=2] {
                    if !mimes.iter().any(|s| s.eq_ignore_ascii_case(alias)) {
                        source.offer(alias.to_string());
                    }
                }
            }
            c.source = Some(source);
        }
        device.set_selection(c.source.as_ref(), serial);
        let _ = self.conn.flush();
    }

    pub(in crate::host) fn read_clipboard(&mut self, ticket: u64, mime: &str) -> bool {
        let c = &self.state.clipboard;
        let (Some(offer), Ok((reader, writer))) = (&c.selection, std::io::pipe()) else {
            return false;
        };
        offer.receive(mime.to_owned(), writer.as_fd());
        drop(writer);
        let _ = self.conn.flush();
        let sender = c.sender.clone();
        let wake = c.wake.clone();
        std::thread::Builder::new()
            .name("desktop-paste".into())
            .spawn(move || {
                let data =
                    read_within(reader.into(), PASTE_LIMIT, PIPE_IDLE, PIPE_TOTAL).map(Arc::from);
                if sender.send(ClipboardEvent::Read { ticket, data }).is_ok() {
                    wake.notify();
                }
            })
            .is_ok()
    }
}

wayland_client::delegate_noop!(SeatState: ignore wl_data_device_manager::WlDataDeviceManager);

impl Dispatch<wl_data_source::WlDataSource, u32> for SeatState {
    fn event(
        state: &mut Self,
        source: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        &id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let c = &mut state.clipboard;
        if c.source.as_ref() != Some(source) {
            return;
        }
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                c.events.push_back(ClipboardEvent::Send {
                    id,
                    mime: mime_type.into(),
                    fd,
                });
            }
            wl_data_source::Event::Cancelled => {
                source.destroy();
                c.source = None;
                c.events.push_back(ClipboardEvent::Cancelled(id));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for SeatState {
    fn event(
        state: &mut Self,
        offer: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && let Some((pending, types)) = &mut state.clipboard.pending
            && pending == offer
            && types.len() < 256
            && mime_type.len() <= 1024
        {
            types.push(mime_type.into());
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for SeatState {
    fn event(
        state: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let c = &mut state.clipboard;
        match event {
            wl_data_device::Event::DataOffer { id } => {
                if let Some((prev, _)) = c.pending.replace((id, Vec::new())) {
                    prev.destroy();
                }
            }
            wl_data_device::Event::Enter { .. } => {
                // A drag offer shares this device but isn't a clipboard selection.
                if let Some((drag, _)) = c.pending.take() {
                    drag.destroy();
                }
            }
            wl_data_device::Event::Selection { id } => {
                if let Some(prev) = c.selection.take() {
                    prev.destroy();
                }
                let mut types = Vec::new();
                if let Some((offer, mimes)) = c.pending.take() {
                    if Some(&offer) == id.as_ref() {
                        types = mimes;
                        c.selection = Some(offer);
                    } else {
                        offer.destroy();
                    }
                }
                // The compositor echoes our own offer. Keep the local fast path.
                if c.source.is_none() {
                    c.events.push_back(ClipboardEvent::Selection(types));
                }
            }
            _ => {}
        }
    }

    wayland_client::event_created_child!(SeatState, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

#[cfg(test)]
mod tests;
