//! DRM timeline syncobjs, for explicit synchronisation of program buffers (`linux-drm-syncobj-v1`;
//! `04c` C7 with K2: a buffer is never sampled before it is ready, and never waited for).
//!
//! A program's commit names an acquire point (the buffer may be read once it signals) and a
//! release point (signal it when the commit's buffer is no longer read). The Stage holds the DRM
//! render node of its device; it imports each timeline the program hands over once and keeps the
//! handle while anything holds the timeline (DR-38), turns an acquire point into an eventfd that
//! joins its `epoll` set (`DRM_IOCTL_SYNCOBJ_EVENTFD`), and signals a release point from the CPU
//! once the last frame that sampled the buffer has completed. DECISIONS.md DR-11.

use rustix::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use rustix::ioctl::{Opcode, Updater, ioctl, opcode};
use std::io;

#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct Create {
    handle: u32,
    flags: u32,
}

#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct Destroy {
    handle: u32,
    pad: u32,
}

#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct Handle {
    handle: u32,
    flags: u32,
    fd: i32,
    pad: u32,
}

#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct TimelineArray {
    handles: u64,
    points: u64,
    count_handles: u32,
    flags: u32,
}

#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct TimelineWait {
    handles: u64,
    points: u64,
    timeout_nsec: i64,
    count_handles: u32,
    flags: u32,
    first_signaled: u32,
    pad: u32,
}

#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct EventFd {
    handle: u32,
    flags: u32,
    point: u64,
    fd: i32,
    pad: u32,
}

/// `struct drm_syncobj_timeline_wait` with Linux 6.4's deadline hint.
#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct TimelineWaitDeadline {
    handles: u64,
    points: u64,
    timeout_nsec: i64,
    count_handles: u32,
    flags: u32,
    first_signaled: u32,
    pad: u32,
    deadline_nsec: u64,
}

/// `struct drm_version`: the driver's name, for what its fences do with a deadline.
#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads and writes these fields through the ioctl's pointer"
)]
struct Version {
    major: i32,
    minor: i32,
    patchlevel: i32,
    name_len: usize,
    name: *mut u8,
    date_len: usize,
    date: *mut u8,
    desc_len: usize,
    desc: *mut u8,
}

/// `DRM_SYNCOBJ_CREATE_SIGNALED`: a binary syncobj that starts signalled.
const CREATE_SIGNALED: u32 = 1;
/// `DRM_SYNCOBJ_WAIT_FLAGS_WAIT_DEADLINE`: set the fence's deadline to `deadline_nsec`.
const WAIT_DEADLINE: u32 = 1 << 3;

const VERSION: Opcode = opcode::read_write::<Version>(b'd', 0x00);
const TIMELINE_WAIT_DEADLINE: Opcode = opcode::read_write::<TimelineWaitDeadline>(b'd', 0xCA);
const CREATE: Opcode = opcode::read_write::<Create>(b'd', 0xBF);
const DESTROY: Opcode = opcode::read_write::<Destroy>(b'd', 0xC0);
const HANDLE_TO_FD: Opcode = opcode::read_write::<Handle>(b'd', 0xC1);
const FD_TO_HANDLE: Opcode = opcode::read_write::<Handle>(b'd', 0xC2);
const TIMELINE_WAIT: Opcode = opcode::read_write::<TimelineWait>(b'd', 0xCA);
const TIMELINE_SIGNAL: Opcode = opcode::read_write::<TimelineArray>(b'd', 0xCD);
const EVENTFD: Opcode = opcode::read_write::<EventFd>(b'd', 0xCF);

/// `linux/sync_file.h`: `struct sync_set_deadline`.
#[repr(C)]
#[allow(
    dead_code,
    reason = "the kernel reads these fields through the ioctl's pointer"
)]
struct SetDeadline {
    deadline_ns: u64,
    pad: u64,
}

const SET_DEADLINE: Opcode = opcode::write::<SetDeadline>(b'>', 5);

/// Tells the driver when the work behind sync file `fd` must be done: `deadline_ns` on
/// `CLOCK_MONOTONIC` (a frame's target vblank). A display commit with this fence as its input
/// fence sets the same deadline in the kernel; a headless or nested host does not, so the Stage
/// sets it itself (DR-25). Drivers use it to raise the GPU's clock for work that would otherwise
/// finish late (i915 boosts the request). Fails harmlessly on a kernel without the call.
pub fn set_fence_deadline(fd: BorrowedFd<'_>, deadline_ns: u64) -> io::Result<()> {
    let arg = SetDeadline {
        deadline_ns,
        pad: 0,
    };
    // SAFETY: SYNC_IOC_SET_DEADLINE reads one `sync_set_deadline` through the pointer; `arg`
    // lives for the call; a file that is not a sync file answers ENOTTY.
    unsafe {
        ioctl(
            fd,
            rustix::ioctl::Setter::<SET_DEADLINE, SetDeadline>::new(arg),
        )
    }?;
    Ok(())
}

/// Reads and clears a non-blocking eventfd's counter: how many signals it has had since it was
/// last read (0 when none, or when `fd` is not readable).
pub fn read_eventfd(fd: BorrowedFd<'_>) -> u64 {
    let mut buf = [0u8; 8];
    match rustix::io::read(fd, &mut buf) {
        Ok(8) => u64::from_ne_bytes(buf),
        _ => 0,
    }
}

/// The DRM render node the Stage's device answers to, for syncobj calls.
#[derive(Debug)]
pub struct DrmSync {
    fd: OwnedFd,
}

impl DrmSync {
    /// Opens render node `minor` (`/dev/dri/renderD<minor>`), or, without one, the first render
    /// node there is.
    pub fn open(minor: Option<i64>) -> io::Result<DrmSync> {
        let open = |path: &str| {
            rustix::fs::open(
                path,
                rustix::fs::OFlags::RDWR | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty(),
            )
            .map_err(io::Error::from)
        };
        if let Some(m) = minor {
            return open(&format!("/dev/dri/renderD{m}")).map(|fd| DrmSync { fd });
        }
        for m in 128..192 {
            if let Ok(fd) = open(&format!("/dev/dri/renderD{m}")) {
                return Ok(DrmSync { fd });
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no DRM render node",
        ))
    }

    /// Imports a syncobj file descriptor (a program's timeline): a handle on this node.
    pub fn import(&self, fd: BorrowedFd<'_>) -> io::Result<u32> {
        let mut arg = Handle {
            handle: 0,
            flags: 0,
            fd: fd.as_raw_fd(),
            pad: 0,
        };
        // SAFETY: FD_TO_HANDLE takes a `drm_syncobj_handle`, which `Handle` mirrors field for field;
        // the kernel reads `fd` and writes `handle`.
        unsafe {
            ioctl(
                self.fd.as_fd(),
                Updater::<FD_TO_HANDLE, Handle>::new(&mut arg),
            )
        }?;
        Ok(arg.handle)
    }

    /// Releases a handle (the syncobj lives on while others hold it).
    pub fn destroy(&self, handle: u32) {
        let mut arg = Destroy { handle, pad: 0 };
        // SAFETY: DESTROY takes a `drm_syncobj_destroy`, mirrored by `Destroy`.
        let _ = unsafe { ioctl(self.fd.as_fd(), Updater::<DESTROY, Destroy>::new(&mut arg)) };
    }

    /// A new timeline syncobj (a program's side, for tests).
    pub fn create(&self) -> io::Result<u32> {
        let mut arg = Create {
            handle: 0,
            flags: 0,
        };
        // SAFETY: CREATE takes a `drm_syncobj_create`, mirrored by `Create`; the kernel writes
        // `handle`.
        unsafe { ioctl(self.fd.as_fd(), Updater::<CREATE, Create>::new(&mut arg)) }?;
        Ok(arg.handle)
    }

    /// The file descriptor of a syncobj, as a program hands it to the compositor.
    pub fn export(&self, handle: u32) -> io::Result<OwnedFd> {
        let mut arg = Handle {
            handle,
            flags: 0,
            fd: -1,
            pad: 0,
        };
        // SAFETY: HANDLE_TO_FD takes a `drm_syncobj_handle`; the kernel writes `fd`, a new file
        // descriptor this process owns.
        unsafe {
            ioctl(
                self.fd.as_fd(),
                Updater::<HANDLE_TO_FD, Handle>::new(&mut arg),
            )
        }?;
        // SAFETY: a fresh descriptor the kernel just opened for us.
        Ok(unsafe { OwnedFd::from_raw_fd(arg.fd) })
    }

    /// Signals point `point` of timeline `handle` now.
    pub fn signal(&self, handle: u32, point: u64) -> io::Result<()> {
        let (handles, points) = ([handle], [point]);
        let mut arg = TimelineArray {
            handles: handles.as_ptr() as u64,
            points: points.as_ptr() as u64,
            count_handles: 1,
            flags: 0,
        };
        // SAFETY: TIMELINE_SIGNAL takes a `drm_syncobj_timeline_array` whose arrays hold
        // `count_handles` entries; both locals outlive the call.
        unsafe {
            ioctl(
                self.fd.as_fd(),
                Updater::<TIMELINE_SIGNAL, TimelineArray>::new(&mut arg),
            )
        }?;
        Ok(())
    }

    /// Whether point `point` of timeline `handle` has signalled (no waiting).
    pub fn is_signalled(&self, handle: u32, point: u64) -> io::Result<bool> {
        let (handles, points) = ([handle], [point]);
        let mut arg = TimelineWait {
            handles: handles.as_ptr() as u64,
            points: points.as_ptr() as u64,
            timeout_nsec: 0,
            count_handles: 1,
            flags: 0,
            first_signaled: 0,
            pad: 0,
        };
        // SAFETY: TIMELINE_WAIT takes a `drm_syncobj_timeline_wait` whose arrays hold
        // `count_handles` entries; an absolute timeout of 0 returns at once.
        match unsafe {
            ioctl(
                self.fd.as_fd(),
                Updater::<TIMELINE_WAIT, TimelineWait>::new(&mut arg),
            )
        } {
            Ok(()) => Ok(true),
            Err(rustix::io::Errno::TIME) | Err(rustix::io::Errno::INVAL) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// An eventfd that becomes readable when point `point` of timeline `handle` signals (at once
    /// if it has).
    pub fn eventfd(&self, handle: u32, point: u64) -> io::Result<OwnedFd> {
        let efd = rustix::event::eventfd(
            0,
            rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
        )?;
        self.arm_eventfd(handle, point, efd.as_fd())?;
        Ok(efd)
    }

    /// Adds one to eventfd `efd`'s counter when point `point` of timeline `handle` signals (at
    /// once if it has; Linux 6.6). Each call registers one signal, so one eventfd can be armed
    /// again and again (render's DR-60: a frame slot's).
    pub fn arm_eventfd(&self, handle: u32, point: u64, efd: BorrowedFd<'_>) -> io::Result<()> {
        let mut arg = EventFd {
            handle,
            flags: 0,
            point,
            fd: efd.as_raw_fd(),
            pad: 0,
        };
        // SAFETY: EVENTFD takes a `drm_syncobj_eventfd`, mirrored by `EventFd`; the kernel takes
        // its own reference to the eventfd and to the syncobj.
        unsafe { ioctl(self.fd.as_fd(), Updater::<EVENTFD, EventFd>::new(&mut arg)) }?;
        Ok(())
    }

    /// A binary syncobj that is already signalled (the eventfd probe).
    pub fn create_signalled(&self) -> io::Result<u32> {
        let mut arg = Create {
            handle: 0,
            flags: CREATE_SIGNALED,
        };
        // SAFETY: CREATE takes a `drm_syncobj_create`, mirrored by `Create`; the kernel writes
        // `handle`.
        unsafe { ioctl(self.fd.as_fd(), Updater::<CREATE, Create>::new(&mut arg)) }?;
        Ok(arg.handle)
    }

    /// Whether this kernel and driver signal an eventfd from a syncobj (`DRM_IOCTL_SYNCOBJ_EVENTFD`,
    /// Linux 6.6 with a driver that has timeline syncobjs): an eventfd armed on a signalled
    /// syncobj must count one at once.
    pub fn eventfd_works(&self) -> bool {
        let Ok(handle) = self.create_signalled() else {
            return false;
        };
        let fired = self
            .eventfd(handle, 0)
            .is_ok_and(|efd| read_eventfd(efd.as_fd()) == 1);
        self.destroy(handle);
        fired
    }

    /// Tells the driver that point `point` of timeline `handle` is needed by `deadline_ns` on
    /// `CLOCK_MONOTONIC` (Linux 6.4): a zero-timeout wait that sets the deadline on the point's
    /// fence, as [`set_fence_deadline`] does on a sync file. Never waits.
    pub fn set_deadline(&self, handle: u32, point: u64, deadline_ns: u64) -> io::Result<()> {
        let (handles, points) = ([handle], [point]);
        let mut arg = TimelineWaitDeadline {
            handles: handles.as_ptr() as u64,
            points: points.as_ptr() as u64,
            timeout_nsec: 0,
            count_handles: 1,
            flags: WAIT_DEADLINE,
            first_signaled: 0,
            pad: 0,
            deadline_nsec: deadline_ns,
        };
        // SAFETY: TIMELINE_WAIT takes a `drm_syncobj_timeline_wait` (with Linux 6.4's
        // `deadline_nsec`, mirrored by `TimelineWaitDeadline`) whose arrays hold `count_handles`
        // entries; both locals outlive the call; an absolute timeout of 0 returns at once.
        match unsafe {
            ioctl(
                self.fd.as_fd(),
                Updater::<TIMELINE_WAIT_DEADLINE, TimelineWaitDeadline>::new(&mut arg),
            )
        } {
            Ok(()) | Err(rustix::io::Errno::TIME) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// The name of the node's kernel driver ("i915", "xe", "amdgpu", …).
    pub fn driver_name(&self) -> io::Result<String> {
        let mut name = [0u8; 32];
        let mut arg = Version {
            major: 0,
            minor: 0,
            patchlevel: 0,
            name_len: name.len(),
            name: name.as_mut_ptr(),
            date_len: 0,
            date: std::ptr::null_mut(),
            desc_len: 0,
            desc: std::ptr::null_mut(),
        };
        // SAFETY: VERSION takes a `drm_version`, mirrored by `Version`; the kernel writes at most
        // `name_len` bytes into `name`, which lives for the call, and nothing into the empty date
        // and description buffers.
        unsafe { ioctl(self.fd.as_fd(), Updater::<VERSION, Version>::new(&mut arg)) }?;
        let len = arg.name_len.min(name.len());
        Ok(String::from_utf8_lossy(&name[..len])
            .trim_end_matches('\0')
            .to_string())
    }

    /// The readiness of a program's acquire point: an eventfd for the Stage's `epoll` set.
    pub fn watch(&self, timeline: BorrowedFd<'_>, point: u64) -> io::Result<OwnedFd> {
        let handle = self.import(timeline)?;
        let r = self.eventfd(handle, point);
        self.destroy(handle);
        r
    }

    /// Signals a program's release point.
    pub fn signal_point(&self, timeline: BorrowedFd<'_>, point: u64) -> io::Result<()> {
        let handle = self.import(timeline)?;
        let r = self.signal(handle, point);
        self.destroy(handle);
        r
    }

    /// Whether a program's point has signalled.
    pub fn point_signalled(&self, timeline: BorrowedFd<'_>, point: u64) -> io::Result<bool> {
        let handle = self.import(timeline)?;
        let r = self.is_signalled(handle, point);
        self.destroy(handle);
        r
    }
}
