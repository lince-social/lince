//! Test doubles for the host's seams: a KMS device that records commits and replays flips, a
//! scripted session, input and hot-plug sources, and an allocator. Plus a snapshot shaped like
//! the reference laptop (an eDP panel and an HDMI monitor on an i915 with three pipes).

use crate::hotplug::HotplugSource;
use crate::input::RawInput;
use crate::input::libinput::InputSource;
use crate::kms::commit::{AtomicRequest, CommitFlags};
use crate::kms::device::{DumbBuffer, FbPlanes, FlipEvent, KmsDevice, Pixels};
use crate::kms::formats::{
    FormatModifiers, I915_X_TILED, I915_Y_TILED, I915_Y_TILED_GEN12_RC_CCS, MOD_LINEAR, XRGB8888,
};
use crate::kms::model::*;
use crate::scanout::{RingRequest, ScanoutAllocator, ScanoutBuffer};
use crate::session::{DeviceAccess, Session, SessionEvent};
use lince_stage::gpu::TargetImage;
use lince_stage::gpu::target::{SDR_TARGET, TargetFormat};
use lince_stage::time::Ns;
use rustix::event::{EventfdFlags, eventfd};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

fn efd() -> OwnedFd {
    eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("eventfd")
}

fn poke(fd: &OwnedFd) {
    let _ = rustix::io::write(fd, &1u64.to_ne_bytes());
}

fn drain(fd: &OwnedFd) {
    let mut b = [0u8; 8];
    let _ = rustix::io::read(fd, &mut b);
}

/// Property ids shared by name across objects, as the kernel does.
pub fn prop_id(name: &str) -> u32 {
    const NAMES: &[&str] = &[
        "CRTC_ID",
        "link-status",
        "vrr_capable",
        "EDID",
        "ACTIVE",
        "MODE_ID",
        "VRR_ENABLED",
        "GAMMA_LUT",
        "DEGAMMA_LUT",
        "CTM",
        "type",
        "FB_ID",
        "SRC_X",
        "SRC_Y",
        "SRC_W",
        "SRC_H",
        "CRTC_X",
        "CRTC_Y",
        "CRTC_W",
        "CRTC_H",
        "IN_FENCE_FD",
        "FB_DAMAGE_CLIPS",
        "rotation",
        "alpha",
        "pixel blend mode",
        "IN_FORMATS",
    ];
    500 + NAMES
        .iter()
        .position(|n| *n == name)
        .expect("known property") as u32
}

/// A property as the kernel reports it, for tests that add one to a snapshot.
pub fn prop(name: &str, value: u64) -> Prop {
    p(name, value)
}

fn p(name: &str, value: u64) -> Prop {
    let kind = match name {
        "link-status" => PropKind::Enum(vec![("Good".into(), 0), ("Bad".into(), 1)]),
        "type" => PropKind::Enum(vec![
            ("Overlay".into(), 0),
            ("Primary".into(), 1),
            ("Cursor".into(), 2),
        ]),
        "rotation" => PropKind::Bitmask(vec![("rotate-0".into(), 0), ("rotate-180".into(), 2)]),
        "pixel blend mode" => PropKind::Enum(vec![
            ("None".into(), 2),
            ("Pre-multiplied".into(), 0),
            ("Coverage".into(), 1),
        ]),
        "EDID" | "MODE_ID" | "GAMMA_LUT" | "DEGAMMA_LUT" | "CTM" | "FB_DAMAGE_CLIPS"
        | "IN_FORMATS" => PropKind::Blob,
        "CRTC_ID" | "FB_ID" => PropKind::Object,
        "CRTC_X" | "CRTC_Y" | "IN_FENCE_FD" => PropKind::SignedRange {
            min: i64::from(i32::MIN),
            max: i64::from(i32::MAX),
        },
        _ => PropKind::Range {
            min: 0,
            max: u64::MAX,
        },
    };
    Prop {
        id: prop_id(name),
        name: name.into(),
        value,
        kind,
        immutable: false,
        atomic: false,
    }
}

pub fn mode(w: u16, h: u16, clock: u32, htotal: u16, vtotal: u16, preferred: bool) -> Mode {
    Mode {
        name: format!("{w}x{h}"),
        clock,
        hdisplay: w,
        hsync_start: w + 48,
        hsync_end: w + 80,
        htotal,
        hskew: 0,
        vdisplay: h,
        vsync_start: h + 3,
        vsync_end: h + 8,
        vtotal,
        vscan: 0,
        vrefresh: 60,
        flags: 0,
        kind: if preferred { MODE_TYPE_PREFERRED } else { 0 },
    }
}

/// The panel of the reference laptop: 1366×768 at 60 Hz (clock 76.3 MHz over 1592 × 798).
pub fn panel_mode() -> Mode {
    mode(1366, 768, 76_300, 1592, 798, true)
}

/// A 1920×1080 monitor at exactly 60 Hz.
pub fn monitor_mode() -> Mode {
    mode(1920, 1080, 148_500, 2200, 1125, true)
}

pub fn connector(
    id: u32,
    kind: u32,
    connected: bool,
    modes: Vec<Mode>,
    encoder: u32,
    current_encoder: u32,
    vrr: bool,
) -> Connector {
    Connector {
        id,
        kind,
        kind_id: 1,
        name: Connector::name_of(kind, 1),
        connection: if connected {
            Connection::Connected
        } else {
            Connection::Disconnected
        },
        mm: [300, 200],
        modes: if connected { modes } else { Vec::new() },
        encoders: vec![encoder],
        encoder: current_encoder,
        props: Props(vec![
            p("CRTC_ID", 0),
            p("link-status", 0),
            p("vrr_capable", u64::from(vrr)),
            p("EDID", 0),
        ]),
    }
}

fn plane(id: u32, kind: PlaneKind, crtc_index: usize, crtc: u32) -> Plane {
    let formats = vec![FormatModifiers {
        fourcc: XRGB8888,
        modifiers: vec![
            I915_Y_TILED_GEN12_RC_CCS,
            I915_Y_TILED,
            I915_X_TILED,
            MOD_LINEAR,
        ],
    }];
    let mut props = vec![
        p("type", kind as u64),
        p("FB_ID", 0),
        p("CRTC_ID", u64::from(crtc)),
    ];
    for n in [
        "SRC_X", "SRC_Y", "SRC_W", "SRC_H", "CRTC_X", "CRTC_Y", "CRTC_W", "CRTC_H",
    ] {
        props.push(p(n, 0));
    }
    let kind_value = match kind {
        PlaneKind::Overlay => 0,
        PlaneKind::Primary => 1,
        PlaneKind::Cursor => 2,
    };
    props[0] = p("type", kind_value);
    if kind == PlaneKind::Primary {
        for n in [
            "IN_FENCE_FD",
            "FB_DAMAGE_CLIPS",
            "rotation",
            "alpha",
            "pixel blend mode",
        ] {
            props.push(p(n, 0));
        }
    }
    Plane {
        id,
        kind,
        possible_crtcs: 1 << crtc_index,
        crtc,
        fb: 0,
        formats: vec![XRGB8888],
        in_formats: formats,
        props: Props(props),
    }
}

/// The reference laptop: eDP-1 (id 77, driven by CRTC 51 at index 0 by the previous master) and
/// HDMI-A-1 (id 88); a DP connector (id 99) unplugged; three CRTCs with a primary and a cursor
/// plane each, and overlay planes (two on the first CRTC, one on the second).
pub fn laptop() -> KmsSnapshot {
    let crtc = |id: u32, index: usize, active: bool| Crtc {
        id,
        index,
        mode: None,
        props: Props(vec![
            p("ACTIVE", u64::from(active)),
            p("MODE_ID", 0),
            p("VRR_ENABLED", 0),
            p("GAMMA_LUT", 0),
            p("DEGAMMA_LUT", 0),
            p("CTM", 0),
        ]),
    };
    KmsSnapshot {
        driver: "i915".into(),
        caps: Caps {
            cursor_width: 256,
            cursor_height: 256,
            addfb2_modifiers: true,
            timestamp_monotonic: true,
            crtc_in_vblank_event: true,
            ..Caps::default()
        },
        crtcs: vec![crtc(51, 0, true), crtc(52, 1, false), crtc(53, 2, false)],
        connectors: vec![
            connector(77, 14, true, vec![panel_mode()], 61, 61, false),
            connector(
                88,
                11,
                true,
                vec![monitor_mode(), mode(1280, 720, 74_250, 1650, 750, false)],
                62,
                0,
                true,
            ),
            connector(99, 10, false, vec![], 63, 0, false),
        ],
        encoders: vec![
            Encoder {
                id: 61,
                kind: 2,
                crtc: 51,
                possible_crtcs: 0b111,
            },
            Encoder {
                id: 62,
                kind: 2,
                crtc: 0,
                possible_crtcs: 0b111,
            },
            Encoder {
                id: 63,
                kind: 2,
                crtc: 0,
                possible_crtcs: 0b111,
            },
        ],
        planes: vec![
            plane(31, PlaneKind::Primary, 0, 51),
            plane(32, PlaneKind::Cursor, 0, 0),
            plane(41, PlaneKind::Primary, 1, 0),
            plane(42, PlaneKind::Cursor, 1, 0),
            plane(45, PlaneKind::Primary, 2, 0),
            plane(46, PlaneKind::Cursor, 2, 0),
            plane(35, PlaneKind::Overlay, 0, 0),
            plane(36, PlaneKind::Overlay, 0, 0),
            plane(43, PlaneKind::Overlay, 1, 0),
        ],
    }
}

/// A recording KMS device.
pub struct MockDevice {
    pub snap: Mutex<KmsSnapshot>,
    pub commits: Mutex<Vec<(AtomicRequest, CommitFlags)>>,
    /// Errors the next commits return (front first).
    pub fail: Mutex<VecDeque<i32>>,
    /// Test commits showing a framebuffer of one of these modifiers fail.
    pub refuse_modifiers: Mutex<Vec<u64>>,
    events: Mutex<Vec<FlipEvent>>,
    evfd: OwnedFd,
    pub blobs: Mutex<HashMap<u32, Vec<u8>>>,
    pub destroyed_blobs: Mutex<Vec<u32>>,
    pub fbs: Mutex<HashMap<u32, FbPlanes>>,
    pub removed_fbs: Mutex<Vec<u32>>,
    next: AtomicU32,
    seq: AtomicU32,
    /// The time the next automatic flip reports, and the vblank time queries return.
    pub clock: AtomicU64,
    pub forced_probes: AtomicU32,
}

impl MockDevice {
    pub fn new(snap: KmsSnapshot) -> MockDevice {
        MockDevice {
            snap: Mutex::new(snap),
            commits: Mutex::new(Vec::new()),
            fail: Mutex::new(VecDeque::new()),
            refuse_modifiers: Mutex::new(Vec::new()),
            events: Mutex::new(Vec::new()),
            evfd: efd(),
            blobs: Mutex::new(HashMap::new()),
            destroyed_blobs: Mutex::new(Vec::new()),
            fbs: Mutex::new(HashMap::new()),
            removed_fbs: Mutex::new(Vec::new()),
            next: AtomicU32::new(1000),
            seq: AtomicU32::new(0),
            clock: AtomicU64::new(1_000_000_000),
            forced_probes: AtomicU32::new(0),
        }
    }

    /// The kernel finished a commit on `crtc` at `ts`.
    pub fn flip(&self, crtc: u32, ts: Ns) {
        let sequence = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        self.events
            .lock()
            .expect("lock")
            .push(FlipEvent { crtc, sequence, ts });
        poke(&self.evfd);
    }

    pub fn last_commit(&self) -> (AtomicRequest, CommitFlags) {
        self.commits
            .lock()
            .expect("lock")
            .last()
            .cloned()
            .expect("a commit")
    }

    pub fn commit_count(&self) -> usize {
        self.commits.lock().expect("lock").len()
    }

    pub fn fail_next(&self, errno: i32) {
        self.fail.lock().expect("lock").push_back(errno);
    }

    pub fn fb_modifier(&self, fb: u32) -> Option<u64> {
        self.fbs
            .lock()
            .expect("lock")
            .get(&fb)
            .and_then(|f| f.modifier)
    }

    fn id(&self) -> u32 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// The CRTCs a request enables (`ACTIVE` = 1) or flips (planes routed to them).
    fn crtcs_of(&self, req: &AtomicRequest) -> Vec<u32> {
        let snap = self.snap.lock().expect("lock");
        let mut out = Vec::new();
        for &(obj, prop, value) in req.entries() {
            if prop == prop_id("ACTIVE") && value == 1 && !out.contains(&obj) {
                out.push(obj);
            }
            if prop == prop_id("FB_ID") || prop == prop_id("CRTC_X") {
                let crtc = snap.plane(obj).and_then(|pl| {
                    let routed = req
                        .get(obj, prop_id("CRTC_ID"))
                        .map(|v| v as u32)
                        .filter(|&c| c != 0);
                    routed.or_else(|| {
                        snap.crtcs
                            .iter()
                            .find(|c| pl.can_drive(c.index))
                            .map(|c| c.id)
                    })
                });
                if let Some(c) = crtc
                    && !out.contains(&c)
                {
                    out.push(c);
                }
            }
        }
        out
    }
}

impl KmsDevice for MockDevice {
    fn snapshot(&self, force_probe: bool) -> io::Result<KmsSnapshot> {
        if force_probe {
            self.forced_probes.fetch_add(1, Ordering::Relaxed);
        }
        Ok(self.snap.lock().expect("lock").clone())
    }

    fn create_blob(&self, data: &[u8]) -> io::Result<u32> {
        let id = self.id();
        self.blobs.lock().expect("lock").insert(id, data.to_vec());
        Ok(id)
    }

    fn destroy_blob(&self, id: u32) {
        self.destroyed_blobs.lock().expect("lock").push(id);
    }

    fn prime_import(&self, _fd: BorrowedFd<'_>) -> io::Result<u32> {
        Ok(self.id())
    }

    fn gem_close(&self, _handle: u32) {}

    fn add_fb(&self, fb: &FbPlanes) -> io::Result<u32> {
        let id = self.id();
        self.fbs.lock().expect("lock").insert(id, *fb);
        Ok(id)
    }

    fn remove_fb(&self, fb: u32) {
        self.removed_fbs.lock().expect("lock").push(fb);
    }

    fn commit(&self, req: &AtomicRequest, flags: CommitFlags) -> io::Result<()> {
        self.commits
            .lock()
            .expect("lock")
            .push((req.clone(), flags));
        if let Some(e) = self.fail.lock().expect("lock").pop_front() {
            return Err(io::Error::from_raw_os_error(e));
        }
        if flags.test_only {
            let refuse = self.refuse_modifiers.lock().expect("lock").clone();
            let fbs = self.fbs.lock().expect("lock");
            for &(_, prop, value) in req.entries() {
                if prop == prop_id("FB_ID")
                    && fbs
                        .get(&(value as u32))
                        .is_some_and(|f| f.modifier.is_some_and(|m| refuse.contains(&m)))
                {
                    return Err(io::Error::from_raw_os_error(22));
                }
            }
            return Ok(());
        }
        if flags.event && flags.allow_modeset {
            let ts = self.clock.load(Ordering::Relaxed);
            for c in self.crtcs_of(req) {
                self.flip(c, ts);
            }
        }
        Ok(())
    }

    fn read_events(&self, out: &mut Vec<FlipEvent>) -> io::Result<()> {
        drain(&self.evfd);
        out.append(&mut self.events.lock().expect("lock"));
        Ok(())
    }

    fn event_fd(&self) -> BorrowedFd<'_> {
        self.evfd.as_fd()
    }

    fn vblank_time(&self, _crtc_index: usize) -> io::Result<(u32, Ns)> {
        Ok((
            self.seq.load(Ordering::Relaxed),
            self.clock.load(Ordering::Relaxed),
        ))
    }

    fn create_dumb(&self, width: u32, height: u32) -> io::Result<DumbBuffer> {
        Ok(DumbBuffer {
            handle: self.id(),
            width,
            height,
            pitch: width * 4,
            pixels: Pixels::Heap(vec![0; (width * height * 4) as usize]),
        })
    }

    fn destroy_dumb(&self, _buffer: DumbBuffer) {}
}

struct NoAccess;

impl DeviceAccess for NoAccess {
    fn open(&self, _path: &Path) -> io::Result<OwnedFd> {
        Err(io::Error::from_raw_os_error(1))
    }
    fn close(&self, _fd: OwnedFd) {}
}

/// What a scripted session was asked to do.
#[derive(Debug, Default)]
pub struct SessionLog {
    pub queue: VecDeque<SessionEvent>,
    pub switches: Vec<u32>,
    pub acks: u32,
    pub active: bool,
}

/// A scripted session.
pub struct MockSession {
    pub log: Rc<std::cell::RefCell<SessionLog>>,
    fd: OwnedFd,
}

impl MockSession {
    pub fn new() -> (MockSession, Rc<std::cell::RefCell<SessionLog>>) {
        let log = Rc::new(std::cell::RefCell::new(SessionLog {
            active: true,
            ..SessionLog::default()
        }));
        (
            MockSession {
                log: log.clone(),
                fd: efd(),
            },
            log,
        )
    }
}

impl Session for MockSession {
    fn seat_name(&self) -> String {
        "seat0".into()
    }
    fn is_active(&self) -> bool {
        self.log.borrow().active
    }
    fn access(&self) -> Rc<dyn DeviceAccess> {
        Rc::new(NoAccess)
    }
    fn switch_vt(&mut self, vt: u32) -> io::Result<()> {
        self.log.borrow_mut().switches.push(vt);
        Ok(())
    }
    fn ack_pause(&mut self) {
        self.log.borrow_mut().acks += 1;
    }
    fn dispatch(&mut self, out: &mut Vec<SessionEvent>) -> io::Result<()> {
        drain(&self.fd);
        let mut log = self.log.borrow_mut();
        while let Some(e) = log.queue.pop_front() {
            log.active = e == SessionEvent::Resumed;
            out.push(e);
        }
        Ok(())
    }
    fn fd(&self) -> Option<BorrowedFd<'_>> {
        Some(self.fd.as_fd())
    }
}

/// Scripted input.
#[derive(Debug, Default)]
pub struct InputLog {
    pub queue: VecDeque<RawInput>,
    pub suspended: bool,
    pub suspends: u32,
    pub resumes: u32,
    /// The newest LED state: caps, num, scroll.
    pub leds: Option<(bool, bool, bool)>,
}

pub struct MockInput {
    pub log: Rc<std::cell::RefCell<InputLog>>,
    fd: OwnedFd,
}

impl MockInput {
    pub fn new() -> (MockInput, Rc<std::cell::RefCell<InputLog>>) {
        let log = Rc::new(std::cell::RefCell::new(InputLog::default()));
        (
            MockInput {
                log: log.clone(),
                fd: efd(),
            },
            log,
        )
    }
}

impl InputSource for MockInput {
    fn fd(&self) -> Option<BorrowedFd<'_>> {
        Some(self.fd.as_fd())
    }
    fn dispatch(&mut self, out: &mut Vec<RawInput>) -> io::Result<()> {
        drain(&self.fd);
        let mut log = self.log.borrow_mut();
        if !log.suspended {
            out.extend(log.queue.drain(..));
        }
        Ok(())
    }
    fn suspend(&mut self) {
        let mut log = self.log.borrow_mut();
        log.suspended = true;
        log.suspends += 1;
    }
    fn resume(&mut self) -> io::Result<()> {
        let mut log = self.log.borrow_mut();
        log.suspended = false;
        log.resumes += 1;
        Ok(())
    }
    fn set_leds(&mut self, caps: bool, num: bool, scroll: bool) {
        self.log.borrow_mut().leds = Some((caps, num, scroll));
    }
}

/// A hot-plug source that says "changed" when told to.
pub struct MockHotplug {
    pub pending: Rc<std::cell::Cell<bool>>,
    fd: OwnedFd,
}

impl MockHotplug {
    pub fn new() -> (MockHotplug, Rc<std::cell::Cell<bool>>) {
        let pending = Rc::new(std::cell::Cell::new(false));
        (
            MockHotplug {
                pending: pending.clone(),
                fd: efd(),
            },
            pending,
        )
    }
}

impl HotplugSource for MockHotplug {
    fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
    fn drain(&mut self) -> bool {
        drain(&self.fd);
        self.pending.replace(false)
    }
}

/// An allocator of fake buffers whose framebuffers live on the mock device.
pub struct MockAlloc {
    /// What it can make, with plane counts, best first.
    pub supported: Vec<(u64, u32)>,
    pub rings: Rc<std::cell::RefCell<Vec<RingRequest>>>,
    pub released: Rc<std::cell::RefCell<Vec<u32>>>,
    next: u64,
}

impl MockAlloc {
    pub fn new() -> MockAlloc {
        MockAlloc {
            supported: vec![
                (I915_Y_TILED_GEN12_RC_CCS, 2),
                (I915_Y_TILED, 1),
                (I915_X_TILED, 1),
                (MOD_LINEAR, 1),
            ],
            rings: Rc::default(),
            released: Rc::default(),
            next: 1,
        }
    }
}

impl ScanoutAllocator for MockAlloc {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn target_formats(&self) -> Vec<TargetFormat> {
        vec![SDR_TARGET]
    }
    fn modifiers(&self, _fourcc: u32, candidates: &[u64]) -> Vec<(u64, u32)> {
        self.supported
            .iter()
            .copied()
            .filter(|m| candidates.contains(&m.0))
            .collect()
    }
    fn allocate(
        &mut self,
        dev: &dyn KmsDevice,
        req: &RingRequest,
    ) -> io::Result<Vec<ScanoutBuffer>> {
        self.rings.borrow_mut().push(req.clone());
        let modifier = req.modifiers[0];
        let mut out = Vec::new();
        for _ in 0..req.count {
            let planes = self
                .supported
                .iter()
                .find(|m| m.0 == modifier)
                .map_or(1, |m| m.1);
            let mut handles = [0u32; 4];
            for h in handles.iter_mut().take(planes as usize) {
                *h = 1;
            }
            let fb = dev.add_fb(&FbPlanes {
                width: req.width,
                height: req.height,
                fourcc: req.fourcc,
                modifier: Some(modifier),
                handles,
                pitches: [req.width * 4, 128, 0, 0],
                offsets: [0; 4],
            })?;
            out.push(ScanoutBuffer {
                fb,
                key: self.next,
                width: req.width,
                height: req.height,
                modifier,
            });
            self.next += 1;
        }
        Ok(out)
    }
    fn target(&self, buf: &ScanoutBuffer, index: u32, age: u8) -> TargetImage {
        let mut t = TargetImage::null(buf.width, buf.height, age);
        t.index = index;
        t
    }
    fn release(&mut self, dev: &dyn KmsDevice, buf: ScanoutBuffer) {
        dev.remove_fb(buf.fb);
        self.released.borrow_mut().push(buf.fb);
    }
}
