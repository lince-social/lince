use std::os::fd::OwnedFd;

use smithay::input::Seat;
use smithay::wayland::selection::primary_selection::{
    PrimarySelectionHandler, PrimarySelectionState, clear_primary_selection,
    request_primary_client_selection, set_primary_selection,
};
use smithay::wayland::selection::{SelectionHandler, SelectionSource, SelectionTarget};

use crate::datadevice::Clipboard;
use crate::event::Event;
use crate::state::{SelectionOwner, State};
use crate::types::*;

fn kind_of(t: SelectionTarget) -> SelectionKind {
    match t {
        SelectionTarget::Clipboard => SelectionKind::Clipboard,
        SelectionTarget::Primary => SelectionKind::Primary,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionError {
    Unavailable,
}

impl State {
    pub(crate) fn set_selection(&mut self, kind: SelectionKind, mime_types: Vec<String>) {
        match kind {
            SelectionKind::Clipboard => self.set_clipboard(Clipboard::Native(mime_types), false),
            SelectionKind::Primary => {
                let seat = self.seat.clone();
                set_primary_selection(&self.dh, &seat, mime_types.clone(), SelectionOwner::Native);
                self.x11_offer_selection(kind, Some(mime_types));
            }
        }
    }

    pub(crate) fn clear_selection(&mut self, kind: SelectionKind) {
        match kind {
            SelectionKind::Clipboard => self.set_clipboard(Clipboard::Empty, false),
            SelectionKind::Primary => {
                let seat = self.seat.clone();
                clear_primary_selection(&self.dh, &seat);
                self.x11_offer_selection(kind, None);
            }
        }
    }

    pub(crate) fn request_selection(
        &mut self,
        kind: SelectionKind,
        mime_type: String,
        fd: OwnedFd,
    ) -> Result<(), SelectionError> {
        match kind {
            SelectionKind::Clipboard => self.request_clipboard(mime_type, fd),
            SelectionKind::Primary => request_primary_client_selection(&self.seat, mime_type, fd)
                .map_err(|_| SelectionError::Unavailable),
        }
    }
}

impl SelectionHandler for State {
    type SelectionUserData = SelectionOwner;

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        let mime_types = source.map(|s| s.mime_types());
        self.x11_offer_selection(kind_of(ty), mime_types.clone());
        self.emit(Event::SelectionChanged {
            kind: kind_of(ty),
            mime_types,
        });
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        owner: &SelectionOwner,
    ) {
        match owner {
            SelectionOwner::X11 => {
                let handle = self.loop_handle.clone();
                if let Some(wm) = self.xwm.as_mut() {
                    let _ = wm.send_selection(ty, mime_type, fd, handle);
                }
            }
            SelectionOwner::Native => self.emit(Event::SelectionRequested {
                kind: kind_of(ty),
                mime_type,
                fd,
            }),
        }
    }
}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection
    }
}
