//! The real session: libseat, which talks to seatd or to logind (whichever runs), gives DRM and
//! evdev devices without root, takes DRM master for the session and gives it back on a virtual
//! terminal switch (DECISIONS.md H-03).
//!
//! libseat calls its listener from inside `libseat_dispatch`; the listener only queues the event.
//! The host stops using the devices first and then acknowledges a pause (`ack_pause` →
//! `libseat_disable_seat`), as libseat asks.

use super::{DeviceAccess, Session, SessionEvent};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct Shared {
    seat: ::libseat::Seat,
    /// Devices opened on the seat, by fd number (libseat closes by device id).
    devices: HashMap<RawFd, ::libseat::Device>,
}

/// Opens devices through the seat.
struct Access(Rc<RefCell<Shared>>);

impl DeviceAccess for Access {
    fn open(&self, path: &Path) -> io::Result<OwnedFd> {
        let mut shared = self
            .0
            .try_borrow_mut()
            .map_err(|_| io::Error::other("the seat is busy (re-entered)"))?;
        let device = shared
            .seat
            .open_device(&path)
            .map_err(|e| io::Error::from_raw_os_error(i32::from(e)))?;
        let raw = device.as_fd().as_raw_fd();
        shared.devices.insert(raw, device);
        // SAFETY: libseat hands the caller ownership of the fd it opened for the device; it never
        // closes it itself (closing a device only tells the seat). The `OwnedFd` is the one owner
        // and `close` below gives the device back to the seat before the fd is dropped.
        Ok(unsafe { OwnedFd::from_raw_fd(raw) })
    }

    fn close(&self, fd: OwnedFd) {
        if let Ok(mut shared) = self.0.try_borrow_mut()
            && let Some(device) = shared.devices.remove(&fd.as_raw_fd())
        {
            let _ = shared.seat.close_device(device);
        }
        drop(fd);
    }
}

/// The session's seat through libseat.
pub struct LibSeat {
    shared: Rc<RefCell<Shared>>,
    events: Rc<RefCell<VecDeque<::libseat::SeatEvent>>>,
    name: String,
    active: bool,
    fd: RawFd,
}

impl std::fmt::Debug for LibSeat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LibSeat")
            .field("name", &self.name)
            .field("active", &self.active)
            .finish()
    }
}

impl LibSeat {
    /// Opens the seat and waits up to `wait` for it to become active (the virtual terminal in
    /// front). Fails when no seat manager accepts this process (another compositor controls
    /// the session, or the process does not run on a seat's terminal).
    pub fn open(wait: Duration) -> io::Result<LibSeat> {
        let events: Rc<RefCell<VecDeque<::libseat::SeatEvent>>> =
            Rc::new(RefCell::new(VecDeque::new()));
        let queue = events.clone();
        let seat = ::libseat::Seat::open(move |_seat, event| queue.borrow_mut().push_back(event)).map_err(|e| io::Error::other(format!("libseat could not open the seat ({e}): run on a free virtual terminal, with seatd or logind")))?;
        let shared = Rc::new(RefCell::new(Shared {
            seat,
            devices: HashMap::new(),
        }));
        let (name, fd) = {
            let mut s = shared.borrow_mut();
            let name = s.seat.name().to_string();
            let fd = s
                .seat
                .get_fd()
                .map(|f| f.as_raw_fd())
                .map_err(|e| io::Error::from_raw_os_error(i32::from(e)))?;
            (name, fd)
        };
        let mut this = LibSeat {
            shared,
            events,
            name,
            active: false,
            fd,
        };
        let deadline = Instant::now() + wait;
        let mut out = Vec::new();
        while !this.active {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the seat did not become active: is this virtual terminal in front?",
                ));
            }
            let ms = left.as_millis().min(100) as i32;
            this.shared
                .borrow_mut()
                .seat
                .dispatch(ms)
                .map_err(|e| io::Error::from_raw_os_error(i32::from(e)))?;
            this.take_events(&mut out);
        }
        Ok(this)
    }

    fn take_events(&mut self, out: &mut Vec<SessionEvent>) {
        while let Some(e) = self.events.borrow_mut().pop_front() {
            match e {
                ::libseat::SeatEvent::Enable => {
                    self.active = true;
                    out.push(SessionEvent::Resumed);
                }
                ::libseat::SeatEvent::Disable => {
                    self.active = false;
                    out.push(SessionEvent::Paused);
                }
            }
        }
    }
}

impl Session for LibSeat {
    fn seat_name(&self) -> String {
        self.name.clone()
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn access(&self) -> Rc<dyn DeviceAccess> {
        Rc::new(Access(self.shared.clone()))
    }

    fn switch_vt(&mut self, vt: u32) -> io::Result<()> {
        self.shared
            .borrow_mut()
            .seat
            .switch_session(vt as i32)
            .map_err(|e| io::Error::from_raw_os_error(i32::from(e)))
    }

    fn ack_pause(&mut self) {
        let _ = self.shared.borrow_mut().seat.disable();
    }

    fn dispatch(&mut self, out: &mut Vec<SessionEvent>) -> io::Result<()> {
        self.shared
            .borrow_mut()
            .seat
            .dispatch(0)
            .map_err(|e| io::Error::from_raw_os_error(i32::from(e)))?;
        self.take_events(out);
        Ok(())
    }

    fn fd(&self) -> Option<BorrowedFd<'_>> {
        // SAFETY: `self.fd` is libseat's connection fd, open for as long as the seat, which
        // `self` owns; the borrow is tied to `self`, so it cannot outlive the fd.
        Some(unsafe { BorrowedFd::borrow_raw(self.fd) })
    }
}
