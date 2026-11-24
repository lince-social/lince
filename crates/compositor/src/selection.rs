//! Clipboard, primary selection and drag-and-drop between programs (`02e` §10.2).
//!
//! Selections a program sets are reported with their MIME types; the compositor never reads
//! their data itself. When the caller wants it, it hands over a pipe's write end with
//! [`State::request_selection`] and a worker reads the other end, size-capped. The caller's own
//! selection (a copy from a native field) is announced with [`State::set_selection`]; programs
//! that ask for it produce [`Event::SelectionRequested`] with the fd to write into. Neither
//! thread ever blocks on a pipe.

use std::os::fd::OwnedFd;

use smithay::input::Seat;
use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::selection::data_device::{
    clear_data_device_selection, request_data_device_client_selection, set_data_device_selection,
    with_source_metadata, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
};
use smithay::wayland::selection::primary_selection::{
    clear_primary_selection, request_primary_client_selection, set_primary_selection, PrimarySelectionHandler,
    PrimarySelectionState,
};
use smithay::wayland::selection::{SelectionHandler, SelectionSource, SelectionTarget};

use crate::event::Event;
use crate::state::{SelectionOwner, State};
use crate::types::*;

fn kind_of(t: SelectionTarget) -> SelectionKind {
    match t {
        SelectionTarget::Clipboard => SelectionKind::Clipboard,
        SelectionTarget::Primary => SelectionKind::Primary,
    }
}

/// Why a selection could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionError {
    /// No program holds that selection, or it does not offer that type.
    Unavailable,
}

impl State {
    pub(crate) fn set_selection(&mut self, kind: SelectionKind, mime_types: Vec<String>) {
        let seat = self.seat.clone();
        match kind {
            SelectionKind::Clipboard => set_data_device_selection(&self.dh, &seat, mime_types.clone(), SelectionOwner::Native),
            SelectionKind::Primary => set_primary_selection(&self.dh, &seat, mime_types.clone(), SelectionOwner::Native),
        }
        self.x11_offer_selection(kind, Some(mime_types));
    }

    pub(crate) fn clear_selection(&mut self, kind: SelectionKind) {
        let seat = self.seat.clone();
        match kind {
            SelectionKind::Clipboard => clear_data_device_selection(&self.dh, &seat),
            SelectionKind::Primary => clear_primary_selection(&self.dh, &seat),
        }
        self.x11_offer_selection(kind, None);
    }

    pub(crate) fn request_selection(&mut self, kind: SelectionKind, mime_type: String, fd: OwnedFd) -> Result<(), SelectionError> {
        let ok = match kind {
            SelectionKind::Clipboard => request_data_device_client_selection(&self.seat, mime_type, fd).is_ok(),
            SelectionKind::Primary => request_primary_client_selection(&self.seat, mime_type, fd).is_ok(),
        };
        if ok { Ok(()) } else { Err(SelectionError::Unavailable) }
    }
}

impl SelectionHandler for State {
    type SelectionUserData = SelectionOwner;

    fn new_selection(&mut self, ty: SelectionTarget, source: Option<SelectionSource>, _seat: Seat<Self>) {
        let mime_types = source.map(|s| s.mime_types());
        // X11 programs see what Wayland programs copy.
        self.x11_offer_selection(kind_of(ty), mime_types.clone());
        self.emit(Event::SelectionChanged { kind: kind_of(ty), mime_types });
    }

    fn send_selection(&mut self, ty: SelectionTarget, mime_type: String, fd: OwnedFd, _seat: Seat<Self>, owner: &SelectionOwner) {
        match owner {
            SelectionOwner::X11 => {
                let handle = self.loop_handle.clone();
                if let Some(wm) = self.xwm.as_mut() {
                    let _ = wm.send_selection(ty, mime_type, fd, handle);
                }
            }
            SelectionOwner::Native => self.emit(Event::SelectionRequested { kind: kind_of(ty), mime_type, fd }),
        }
    }
}

impl DataDeviceHandler for State {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device
    }
}

impl ClientDndGrabHandler for State {
    fn started(&mut self, source: Option<WlDataSource>, icon: Option<WlSurface>, _seat: Seat<Self>) {
        let mime_types = source
            .as_ref()
            .and_then(|s| with_source_metadata(s, |m| m.mime_types.clone()).ok())
            .unwrap_or_default();
        let icon = icon.as_ref().and_then(State::id_of);
        if let Some(i) = icon
            && let Some(r) = self.surfaces.get_mut(&i)
        {
            r.role = Some(Role::DragIcon);
        }
        let origin = self.pointer_target;
        self.emit(Event::DragStarted { mime_types, icon, origin });
    }

    fn dropped(&mut self, target: Option<WlSurface>, validated: bool, _seat: Seat<Self>) {
        let target = target.as_ref().and_then(State::id_of);
        self.emit(Event::DragEnded { target, validated });
    }
}

impl ServerDndGrabHandler for State {}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection
    }
}
