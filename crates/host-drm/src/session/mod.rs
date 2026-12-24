#[allow(
    unsafe_code,
    reason = "libseat hands the caller ownership of each device fd; one block takes it, with its SAFETY argument"
)]
pub mod libseat;

use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Paused,
    Resumed,
}

pub trait DeviceAccess {
    fn open(&self, path: &Path) -> io::Result<OwnedFd>;
    fn close(&self, fd: OwnedFd);
}

pub trait Session {
    fn seat_name(&self) -> String;
    fn is_active(&self) -> bool;
    fn access(&self) -> Rc<dyn DeviceAccess>;
    fn switch_vt(&mut self, vt: u32) -> io::Result<()>;
    fn ack_pause(&mut self);
    fn dispatch(&mut self, out: &mut Vec<SessionEvent>) -> io::Result<()>;
    fn fd(&self) -> Option<BorrowedFd<'_>>;
}
