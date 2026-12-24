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

const CREATE_SIGNALED: u32 = 1;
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

pub fn read_eventfd(fd: BorrowedFd<'_>) -> u64 {
    let mut buf = [0u8; 8];
    match rustix::io::read(fd, &mut buf) {
        Ok(8) => u64::from_ne_bytes(buf),
        _ => 0,
    }
}

#[derive(Debug)]
pub struct DrmSync {
    fd: OwnedFd,
}

impl DrmSync {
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

    pub fn destroy(&self, handle: u32) {
        let mut arg = Destroy { handle, pad: 0 };
        // SAFETY: DESTROY takes a `drm_syncobj_destroy`, mirrored by `Destroy`.
        let _ = unsafe { ioctl(self.fd.as_fd(), Updater::<DESTROY, Destroy>::new(&mut arg)) };
    }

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

    pub fn eventfd(&self, handle: u32, point: u64) -> io::Result<OwnedFd> {
        let efd = rustix::event::eventfd(
            0,
            rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
        )?;
        self.arm_eventfd(handle, point, efd.as_fd())?;
        Ok(efd)
    }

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

    pub fn watch(&self, timeline: BorrowedFd<'_>, point: u64) -> io::Result<OwnedFd> {
        let handle = self.import(timeline)?;
        let r = self.eventfd(handle, point);
        self.destroy(handle);
        r
    }

    pub fn signal_point(&self, timeline: BorrowedFd<'_>, point: u64) -> io::Result<()> {
        let handle = self.import(timeline)?;
        let r = self.signal(handle, point);
        self.destroy(handle);
        r
    }

    pub fn point_signalled(&self, timeline: BorrowedFd<'_>, point: u64) -> io::Result<bool> {
        let handle = self.import(timeline)?;
        let r = self.is_signalled(handle, point);
        self.destroy(handle);
        r
    }
}
