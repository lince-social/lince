//! The session: access to the seat's devices without root, and pause and resume when the
//! virtual terminal changes (design: `04c` C10 R3, "the session releases displays and input
//! devices"; B5).
//!
//! [`Session`] is the seam: [`libseat::LibSeat`] is the real one (seatd or logind, whichever
//! libseat finds); tests drive the host with a scripted one.

#[allow(
    unsafe_code,
    reason = "libseat hands the caller ownership of each device fd; one block takes it, with its SAFETY argument"
)]
pub mod libseat;

use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;

/// What the seat said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The session lost its devices (a switch to another virtual terminal). The host must stop
    /// using them and then acknowledge with [`Session::ack_pause`].
    Paused,
    /// The session has its devices back: DRM master again, input devices to reopen.
    Resumed,
}

/// Opens and closes devices on the seat. Shared by the host and libinput's device callbacks.
pub trait DeviceAccess {
    fn open(&self, path: &Path) -> io::Result<OwnedFd>;
    fn close(&self, fd: OwnedFd);
}

/// The seat of the session.
pub trait Session {
    fn seat_name(&self) -> String;
    /// Whether the session has its devices now.
    fn is_active(&self) -> bool;
    /// The device opener libinput uses too.
    fn access(&self) -> Rc<dyn DeviceAccess>;
    /// Asks for a switch to another virtual terminal; the pause follows as an event.
    fn switch_vt(&mut self, vt: u32) -> io::Result<()>;
    /// Acknowledges a pause once the devices are no longer used.
    fn ack_pause(&mut self);
    /// Reads what the seat said, without blocking.
    fn dispatch(&mut self, out: &mut Vec<SessionEvent>) -> io::Result<()>;
    /// The fd that becomes readable when the seat has something to say.
    fn fd(&self) -> Option<BorrowedFd<'_>>;
}
