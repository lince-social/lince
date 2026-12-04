//! [`DrmHost`]: the Stage's host on the real displays (package B5; design `04` §2, `04c` C4 step
//! 11, C7, C10; `02a` §1.1–1.2).
//!
//! Each output is a connector driven by a CRTC with a primary plane and, when there is one, a
//! cursor plane. A frame is committed the moment the Stage presents it: a non-blocking atomic
//! commit carrying the framebuffer, the render-finished sync file as `IN_FENCE_FD` (the kernel
//! waits for the GPU; the Stage never does), the damage as `FB_DAMAGE_CLIPS`, and the cursor
//! plane when it moved. The page-flip event gives the vblank's sequence and time: that is the
//! output's clock (`HostEvent::Flip`), so each output paces itself. One commit per CRTC is in the
//! kernel at a time; a frame that finds the CRTC busy waits for the flip and goes out then.
//!
//! Mode sets and forced connector probes, which can take the kernel hundreds of milliseconds, run
//! on the helper thread ([`crate::worker`]); the outputs involved are not presentable meanwhile.
//! A switch to another virtual terminal pauses everything (frames in flight are discarded, held
//! keys and buttons released, input closed) and a switch back probes, sets every mode again and
//! redraws everything.
//!
//! The Stage's output list is fixed when it is built: a connector plugged in later takes the slot
//! of one that was unplugged (DECISIONS.md H-05). While the Stage cannot hear that an output is
//! not presentable, such an output refuses targets (`acquire` → `None`).

pub mod arrange;
pub mod magnify;
mod mode_change;
pub mod planes;
pub mod slot;
#[cfg(test)]
mod tests;

pub use planes::{PlaneCandidate, PlanePlan};

use crate::config::DrmConfig;
use crate::cursor::Cursor;
use crate::hotplug::HotplugSource;
use crate::input::layout::{Layout, Placed};
use crate::input::libinput::InputSource;
use crate::input::{RawInput, SeatAction, SeatInput};
use crate::kms::assign::{Assignment, assign, connector_order};
use crate::kms::commit::{AtomicRequest, CommitFlags, OutputProps, PlaneProps, damage_clips};
use crate::kms::device::{FlipEvent, KmsDevice};
use crate::kms::formats::modifier_name;
use crate::kms::model::KmsSnapshot;
use crate::kms::modes::{ModeChoice, select_mode};
use crate::scanout::{RingRequest, ScanoutAllocator, ScanoutBuffer, modifier_tiers};
use crate::session::{Session, SessionEvent};
use crate::worker::{Done, Job, Worker};
use lince_stage::gpu::target::TargetFormat;
use lince_stage::host::{
    AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo,
};
use lince_stage::scene::damage::Region;
use lince_stage::time::{Ns, now_ns};
use rustix::event::epoll;
use rustix::event::{EventfdFlags, eventfd};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use slot::{
    Pending, Planes, REPHASE_AFTER_NS, RETRY_NS, RingBuf, Slot, SlotState, SlotStats, Waiting,
    cursor_commit_at, next_vblank,
};
use std::collections::HashMap;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;

/// Why the host could not start.
#[derive(Debug)]
pub enum DrmError {
    /// libseat refused (no seat manager, or not on a free virtual terminal).
    Session(io::Error),
    /// No KMS device was found, or it could not be opened.
    Device(String),
    /// A scan-out ring could not be made or no configuration passed the kernel's test.
    Scanout(String),
    Input(io::Error),
    Io(io::Error),
}

impl std::fmt::Display for DrmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DrmError::Session(e) => write!(f, "session: {e}"),
            DrmError::Device(e) => write!(f, "KMS device: {e}"),
            DrmError::Scanout(e) => write!(f, "scan-out: {e}"),
            DrmError::Input(e) => write!(f, "input: {e}"),
            DrmError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DrmError {}

impl From<io::Error> for DrmError {
    fn from(e: io::Error) -> Self {
        DrmError::Io(e)
    }
}

/// What the host is built from. Real parts come from [`crate::open_session`]; tests pass mocks.
pub struct Parts {
    pub session: Box<dyn Session>,
    pub dev: Arc<dyn KmsDevice>,
    /// The card node and its device number.
    pub path: PathBuf,
    pub node: (u32, u32),
    pub input: Option<Box<dyn InputSource>>,
    pub hotplug: Option<Box<dyn HotplugSource>>,
    pub worker: Worker,
}

impl std::fmt::Debug for Parts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parts")
            .field("path", &self.path)
            .field("node", &self.node)
            .finish_non_exhaustive()
    }
}

/// A mode set on the helper thread and what it holds.
struct ModesetJob {
    id: u64,
    slots: Vec<usize>,
    blobs: Vec<u32>,
    /// The session generation it belongs to (results of an older one are ignored).
    generation: u64,
}

/// A ring replaced while frames may still render into it or the display still shows it.
struct Retired {
    slot: usize,
    buf: ScanoutBuffer,
    after_serial: u64,
    after_job: Option<u64>,
}

/// Host-wide counters.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
struct HostStats {
    pauses: u64,
    resumes: u64,
    hotplugs: u64,
    probes: u64,
    ignored_connectors: u64,
    commit_errors: u64,
}

/// The Stage's host on the displays.
pub struct DrmHost {
    cfg: DrmConfig,
    session: Box<dyn Session>,
    dev: Arc<dyn KmsDevice>,
    path: PathBuf,
    node: (u32, u32),
    input: Option<Box<dyn InputSource>>,
    hotplug: Option<Box<dyn HotplugSource>>,
    worker: Worker,
    alloc: Box<dyn ScanoutAllocator>,
    snapshot: KmsSnapshot,
    slots: Vec<Slot>,
    descs: Vec<OutputDesc>,
    layout: Layout,
    seat: SeatInput,
    /// What the user chose for touch screens and tablets, by identity (stage DS-117).
    absolute: lince_stage::host::AbsolutePreferences,
    /// The Stage gave a cursor position: the cursor plane follows the Stage, not the host's own
    /// pointer (H-08).
    stage_cursor: bool,
    active: bool,
    generation: u64,
    probe_job: Option<(u64, bool)>,
    modesets: Vec<ModesetJob>,
    retired: Vec<Retired>,
    /// The render-finished sync file of the frame about to be presented, per output.
    render_done: Vec<Option<(u64, OwnedFd)>>,
    keymap: Option<String>,
    /// Events produced outside `poll` (by `present`), reported at the next `poll`.
    queued: Vec<HostEvent>,
    epoll: OwnedFd,
    timer: OwnedFd,
    wake: OwnedFd,
    raw_input: Vec<RawInput>,
    flips: Vec<FlipEvent>,
    /// Framebuffers of program buffers (the plane step), by the Stage's buffer id.
    client_fbs: HashMap<u64, planes::ClientFb>,
    /// Property ids of overlay planes, resolved once.
    plane_props: HashMap<u32, PlaneProps>,
    /// Plan shapes the kernel's test took or refused.
    plane_tests: HashMap<Vec<u64>, bool>,
    stats: HostStats,
    /// The sysfs root the GPU's clock floor is read from (`/sys`; a test's own tree).
    sys: PathBuf,
}

impl std::fmt::Debug for DrmHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrmHost")
            .field("path", &self.path)
            .field("outputs", &self.descs)
            .field("active", &self.active)
            .finish_non_exhaustive()
    }
}

fn arm(fd: &OwnedFd, at: Option<Ns>) {
    let at = at.unwrap_or(0);
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: (at / 1_000_000_000) as i64,
            tv_nsec: (at % 1_000_000_000) as i64,
        },
    };
    let _ = timerfd_settime(fd, TimerfdTimerFlags::ABSTIME, &spec);
}

fn is_busy(e: &io::Error) -> bool {
    e.raw_os_error() == Some(16)
}

/// Frees cursor images that no commit shows any more.
fn free_cursor_images(dev: &dyn KmsDevice, freed: Vec<(crate::kms::device::DumbBuffer, u32)>) {
    for (b, fb) in freed {
        dev.remove_fb(fb);
        dev.destroy_dumb(b);
    }
}

impl DrmHost {
    /// Builds the host on the calling thread (the Stage's): reads the device, chooses outputs,
    /// modes, CRTCs and planes, makes every scan-out ring with a modifier the plane accepts and
    /// the kernel's test passes, and sets the modes. The outputs are presentable when this
    /// returns.
    pub fn new(
        parts: Parts,
        alloc: Box<dyn ScanoutAllocator>,
        cfg: DrmConfig,
    ) -> Result<DrmHost, DrmError> {
        let Parts {
            session,
            dev,
            path,
            node,
            input,
            hotplug,
            worker,
        } = parts;
        let epoll = epoll::create(epoll::CreateFlags::CLOEXEC).map_err(io::Error::from)?;
        let timer = timerfd_create(
            TimerfdClockId::Monotonic,
            TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
        )
        .map_err(io::Error::from)?;
        let wake =
            eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(io::Error::from)?;
        let seat = SeatInput::new(cfg.vt_switch_keys, cfg.emergency_exit);
        let active = session.is_active();
        let mut host = DrmHost {
            cfg,
            session,
            dev,
            path,
            node,
            input,
            hotplug,
            worker,
            alloc,
            snapshot: KmsSnapshot::default(),
            slots: Vec::new(),
            descs: Vec::new(),
            layout: Layout::default(),
            seat,
            absolute: Default::default(),
            stage_cursor: false,
            active,
            generation: 0,
            probe_job: None,
            modesets: Vec::new(),
            retired: Vec::new(),
            render_done: Vec::new(),
            keymap: None,
            queued: Vec::new(),
            epoll,
            timer,
            wake,
            raw_input: Vec::with_capacity(64),
            flips: Vec::with_capacity(8),
            client_fbs: HashMap::new(),
            plane_props: HashMap::new(),
            plane_tests: HashMap::new(),
            stats: HostStats::default(),
            sys: PathBuf::from("/sys"),
        };
        host.register_sources()?;
        host.start()?;
        Ok(host)
    }

    fn register_sources(&self) -> io::Result<()> {
        let add = |fd: BorrowedFd<'_>| {
            epoll::add(
                &self.epoll,
                fd,
                epoll::EventData::new_u64(0),
                epoll::EventFlags::IN,
            )
            .map_err(io::Error::from)
        };
        if let Some(fd) = self.session.fd() {
            add(fd)?;
        }
        add(self.dev.event_fd())?;
        if let Some(i) = &self.input
            && let Some(fd) = i.fd()
        {
            add(fd)?;
        }
        if let Some(h) = &self.hotplug {
            add(h.fd())?;
        }
        add(self.worker.fd())?;
        add(self.timer.as_fd())?;
        add(self.wake.as_fd())?;
        Ok(())
    }

    /// Start-up: probe, choose, allocate, test, set every mode (blocking: the Stage is not
    /// running yet).
    fn start(&mut self) -> Result<(), DrmError> {
        let snap = self
            .dev
            .snapshot(true)
            .or_else(|_| self.dev.snapshot(false))
            .map_err(|e| DrmError::Device(format!("reading resources: {e}")))?;
        self.snapshot = snap;
        let wanted = self.wanted_connectors();
        let asgs = assign(&self.snapshot, &wanted, &[]);
        for a in asgs.into_iter().flatten() {
            match self.make_slot(a) {
                Ok(s) => self.slots.push(s),
                Err(e) => eprintln!("lince-host-drm: connector {} left off: {e}", a.connector),
            }
        }
        let all: Vec<usize> = (0..self.slots.len()).collect();
        if !all.is_empty() {
            let (req, blobs) = self
                .prepare_enable(&all, true, None)
                .map_err(DrmError::Scanout)?;
            let r = self.dev.commit(&req, CommitFlags::MODESET);
            for b in blobs {
                self.dev.destroy_blob(b);
            }
            r.map_err(|e| DrmError::Device(format!("setting the modes: {e}")))?;
            for &s in &all {
                let slot = &mut self.slots[s];
                slot.state = SlotState::Active;
                slot.pending = Some(Pending::Modeset);
                slot.front = Some(0);
                let _ = slot.cursor.committed_now();
                slot.stats.modesets += 1;
            }
            self.read_flips(now_ns(), &mut Vec::new());
            for s in &mut self.slots {
                if s.pending == Some(Pending::Modeset) {
                    s.pending = None;
                }
                if s.last_vblank == 0
                    && let Ok((_, ts)) = self.dev.vblank_time(s.asg.crtc_index)
                {
                    s.last_vblank = ts;
                }
            }
        }
        self.render_done = (0..self.slots.len()).map(|_| None).collect();
        let _ = self.rebuild_descs();
        self.rebuild_layout();
        if let Some(names) = &self.cfg.keymap {
            match crate::keymap::compile(names) {
                Some(text) => {
                    self.keymap = Some(text);
                    self.queued.push(HostEvent::Keymap);
                }
                None => eprintln!(
                    "lince-host-drm: the configured keymap does not compile; the Stage keeps its default"
                ),
            }
        }
        if let Some((rate_hz, delay_ms)) = self.cfg.repeat {
            self.queued.push(HostEvent::Repeat { rate_hz, delay_ms });
        }
        self.update_cursors(now_ns());
        if !self.queued.is_empty() {
            self.signal();
        }
        Ok(())
    }

    /// The connected connectors to drive, in order, at most `max_outputs`.
    fn wanted_connectors(&self) -> Vec<u32> {
        connector_order(&self.snapshot)
            .into_iter()
            .filter(|&c| {
                self.snapshot
                    .connector(c)
                    .is_some_and(|conn| self.cfg.output(&conn.name).enabled)
            })
            .take(self.cfg.max_outputs.min(lince_stage::stage::MAX_OUTPUTS))
            .collect()
    }

    /// A slot for an assignment: mode, properties, cursor plane. No ring yet.
    fn make_slot(&self, a: Assignment) -> Result<Slot, String> {
        let snap = &self.snapshot;
        let conn = snap.connector(a.connector).ok_or("connector gone")?;
        let crtc = snap.crtc(a.crtc).ok_or("CRTC gone")?;
        let primary = snap.plane(a.primary).ok_or("primary plane gone")?;
        let cursor_plane = a.cursor.and_then(|c| snap.plane(c));
        let oc = self.cfg.output(&conn.name);
        let (mi, choice) = select_mode(&conn.modes, oc.mode.as_ref()).ok_or("no mode")?;
        if choice == ModeChoice::ConfiguredMissing {
            eprintln!(
                "lince-host-drm: {}: the configured mode does not exist; using {}",
                conn.name,
                conn.modes[mi].label()
            );
        }
        let mode = conn.modes[mi].clone();
        let props =
            OutputProps::resolve(conn, crtc, primary, cursor_plane).map_err(|e| e.to_string())?;
        let vrr = oc.vrr.unwrap_or(true) && conn.vrr_capable() && props.crtc_vrr_enabled.is_some();
        let scale = oc.scale.unwrap_or(1.0);
        let cursor = match (self.cfg.cursor_plane, &props.cursor) {
            (true, Some(_)) if snap.caps.cursor_width > 0 => {
                let k = scale.round().max(1.0) as u32;
                let side = crate::cursor::plane_side(
                    k,
                    snap.caps.cursor_width.min(snap.caps.cursor_height),
                );
                Cursor::new(
                    self.dev.as_ref(),
                    [side, side],
                    k,
                    snap.caps.cursor_width.min(snap.caps.cursor_height),
                )
                .unwrap_or_else(|e| {
                    eprintln!(
                        "lince-host-drm: {}: no cursor image ({e}); the pointer is not shown",
                        conn.name
                    );
                    Cursor::none()
                })
            }
            _ => Cursor::none(),
        };
        Ok(Slot {
            connector: conn.id,
            name: conn.name.clone(),
            state: SlotState::Off,
            asg: a,
            props,
            mode_label: mode.label(),
            period_ns: mode.period_ns(),
            mode,
            vrr,
            scale,
            position: oc.position,
            ring: Vec::new(),
            frame_no: 0,
            front: None,
            acquired: None,
            pending: None,
            waiting: None,
            cursor,
            magnify: None,
            asked: arrange::Asked::default(),
            planes: Planes::default(),
            cursor_due: None,
            retry_due: None,
            last_vblank: 0,
            completed: 0,
            stats: SlotStats::default(),
        })
    }

    /// Makes the rings the slots lack (or whose size changed) with the best modifier tier the
    /// kernel's test accepts for all of them together, and returns the request that enables them
    /// with the mode blobs it uses. `full`: also turn off what is not ours (planes left on our
    /// CRTCs, connectors and CRTCs nobody drives).
    fn prepare_enable(
        &mut self,
        slots: &[usize],
        full: bool,
        retire_after: Option<u64>,
    ) -> Result<(AtomicRequest, Vec<u32>), String> {
        let fourcc = self.cfg.format;
        let mut tiers: Vec<Vec<Vec<u64>>> = Vec::new();
        for &s in slots {
            let plane = self
                .snapshot
                .plane(self.slots[s].asg.primary)
                .ok_or("primary plane gone")?;
            let supported = self.alloc.modifiers(fourcc, &plane.modifiers_for(fourcc));
            let t = modifier_tiers(&supported);
            if t.is_empty() {
                return Err(format!(
                    "{}: no modifier both the primary plane and the {} allocator have for {}",
                    self.slots[s].name,
                    self.alloc.name(),
                    crate::kms::formats::fourcc_name(fourcc)
                ));
            }
            tiers.push(t);
        }
        let depth = tiers.iter().map(Vec::len).max().unwrap_or(0);
        let mut last_err = String::from("nothing to enable");
        for k in 0..depth {
            for (i, &s) in slots.iter().enumerate() {
                let mods = tiers[i][k.min(tiers[i].len() - 1)].clone();
                if let Err(e) = self.make_ring(s, mods, retire_after) {
                    last_err = e;
                    continue;
                }
            }
            if slots.iter().any(|&s| self.slots[s].ring.is_empty()) {
                continue;
            }
            let (req, blobs) = self.enable_request(slots, full)?;
            match self.dev.commit(&req, CommitFlags::TEST_MODESET) {
                Ok(()) => return Ok((req, blobs)),
                Err(e) => {
                    last_err = format!(
                        "the kernel's test refused modifiers {}: {e}",
                        slots
                            .iter()
                            .map(|&s| modifier_name(self.slots[s].ring[0].buf.modifier))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    for b in blobs {
                        self.dev.destroy_blob(b);
                    }
                }
            }
        }
        Err(last_err)
    }

    /// (Re)makes slot `s`'s ring with `modifiers`, unless it has one of the right size whose
    /// modifier is among them. A replaced ring is released after the mode set `retire_after`
    /// (which stops showing it) is done.
    fn make_ring(
        &mut self,
        s: usize,
        modifiers: Vec<u64>,
        retire_after: Option<u64>,
    ) -> Result<(), String> {
        let (w, h) = self.slots[s].picture();
        let slot = &self.slots[s];
        if let Some(b) = slot.ring.first()
            && (b.buf.width, b.buf.height) == (w, h)
            && modifiers.contains(&b.buf.modifier)
            && slot.ring.len() == self.cfg.ring.clamp(2, 4)
        {
            return Ok(());
        }
        self.retire_ring(s, retire_after);
        let req = RingRequest {
            width: w,
            height: h,
            fourcc: self.cfg.format,
            modifiers,
            count: self.cfg.ring.clamp(2, 4),
        };
        let bufs = self
            .alloc
            .allocate(self.dev.as_ref(), &req)
            .map_err(|e| format!("{}: scan-out ring of {w}x{h}: {e}", self.slots[s].name))?;
        let slot = &mut self.slots[s];
        slot.ring = bufs
            .into_iter()
            .map(|buf| RingBuf {
                buf,
                last_frame: 0,
                last_serial: 0,
            })
            .collect();
        slot.front = None;
        slot.acquired = None;
        Ok(())
    }

    /// Moves slot `s`'s ring aside; it is released once no frame renders into it and the mode set
    /// `after_job` (that stops showing it) is done.
    fn retire_ring(&mut self, s: usize, after_job: Option<u64>) {
        let slot = &mut self.slots[s];
        let ring = std::mem::take(&mut slot.ring);
        for b in ring {
            let after_serial = b.last_serial;
            self.retired.push(Retired {
                slot: s,
                buf: b.buf,
                after_serial,
                after_job,
            });
        }
        slot.front = None;
        slot.acquired = None;
    }

    /// Releases retired buffers that nothing uses any more.
    fn release_retired(&mut self) {
        let mut keep = Vec::with_capacity(self.retired.len());
        for r in std::mem::take(&mut self.retired) {
            let done_rendering = self
                .slots
                .get(r.slot)
                .is_none_or(|s| s.completed >= r.after_serial);
            if done_rendering && r.after_job.is_none() {
                self.alloc.release(self.dev.as_ref(), r.buf);
            } else {
                keep.push(r);
            }
        }
        self.retired = keep;
    }

    /// The request that enables `slots` (their rings exist) and the mode blobs it uses.
    fn enable_request(
        &self,
        slots: &[usize],
        full: bool,
    ) -> Result<(AtomicRequest, Vec<u32>), String> {
        let mut req = AtomicRequest::new();
        let mut blobs = Vec::new();
        for &s in slots {
            let slot = &self.slots[s];
            let blob = self
                .dev
                .create_blob(&slot.mode.to_blob())
                .map_err(|e| format!("{}: mode blob: {e}", slot.name))?;
            blobs.push(blob);
            let fb = slot
                .front
                .and_then(|f| slot.ring.get(f))
                .or(slot.ring.first())
                .map_or(0, |b| b.buf.fb);
            req.enable_output(&slot.props, blob, fb, slot.size(), slot.vrr);
            slot.asked
                .enable_entries(&slot.props, slot.picture(), &mut req);
            req.cursor(
                &slot.props,
                if slot.asked.quarter.is_some() {
                    crate::kms::commit::CursorPlane::Hide
                } else {
                    slot.cursor.plane()
                },
            );
        }
        if full {
            self.turn_off_the_rest(&mut req);
        }
        Ok((req, blobs))
    }

    /// Adds to `req` what turns off everything that is not one of our live outputs: planes on
    /// our CRTCs that are not ours, other active CRTCs and the connectors routed to them.
    fn turn_off_the_rest(&self, req: &mut AtomicRequest) {
        let live: Vec<&Slot> = self
            .slots
            .iter()
            .filter(|s| s.state != SlotState::Off || req.touches(s.asg.crtc))
            .collect();
        let our_crtcs: Vec<u32> = live.iter().map(|s| s.asg.crtc).collect();
        let our_planes: Vec<u32> = live
            .iter()
            .flat_map(|s| std::iter::once(s.asg.primary).chain(s.asg.cursor))
            .collect();
        for p in &self.snapshot.planes {
            if p.crtc != 0
                && !our_planes.contains(&p.id)
                && let (Some(fb), Some(crtc)) = (p.props.id("FB_ID"), p.props.id("CRTC_ID"))
            {
                req.plane_off(p.id, fb, crtc);
            }
        }
        for c in &self.snapshot.connectors {
            if live.iter().any(|s| s.connector == c.id) {
                continue;
            }
            let routed = self.snapshot.current_crtc_of(c).is_some()
                || c.props.value("CRTC_ID").is_some_and(|v| v != 0);
            if routed && let Some(p) = c.props.id("CRTC_ID") {
                req.set(c.id, p, 0);
            }
        }
        for crtc in &self.snapshot.crtcs {
            if our_crtcs.contains(&crtc.id) || !crtc.is_active() {
                continue;
            }
            if let (Some(active), Some(mode)) = (crtc.props.id("ACTIVE"), crtc.props.id("MODE_ID"))
            {
                req.set(crtc.id, active, 0);
                req.set(crtc.id, mode, 0);
            }
        }
    }

    /// The outputs' descriptions from the slots; returns the outputs whose description changed
    /// (phase aside: the Stage re-phases from flips and `vblank_time`).
    fn rebuild_descs(&mut self) -> Vec<OutputId> {
        let old = std::mem::take(&mut self.descs);
        self.descs = self
            .slots
            .iter()
            .map(|s| OutputDesc {
                name: s.name.clone(),
                width: s.picture().0,
                height: s.picture().1,
                period_ns: s.period_ns,
                scale: s.scale,
                phase: (s.last_vblank != 0).then_some(s.last_vblank),
                present_latency_ns: 0,
                needs_present_wait: false,
                reports_presentation: false,
                shows_at_once_when_idle: s.vrr,
            })
            .collect();
        let same = |a: &OutputDesc, b: &OutputDesc| {
            a.name == b.name
                && a.width == b.width
                && a.height == b.height
                && a.period_ns == b.period_ns
                && a.scale == b.scale
                && a.shows_at_once_when_idle == b.shows_at_once_when_idle
        };
        (0..self.descs.len())
            .filter(|&i| old.get(i).is_none_or(|o| !same(o, &self.descs[i])))
            .collect()
    }

    fn rebuild_layout(&mut self) {
        let entries: Vec<Placed> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.state == SlotState::Active)
            .map(|(i, s)| Placed {
                id: i,
                size: s.picture(),
                scale: f64::from(s.scale),
                position: s.position,
            })
            .collect();
        self.layout = Layout::arrange(&entries);
        for (i, slot) in self.slots.iter().enumerate() {
            self.layout.turn(i, slot.asked.shown());
        }
        let touch = self.cfg.touch_output.clone();
        self.seat.absolute_output = touch
            .and_then(|name| self.slots.iter().position(|s| s.name == name))
            .or_else(|| {
                self.slots.iter().position(|s| {
                    self.snapshot
                        .connector(s.connector)
                        .is_some_and(|c| crate::kms::model::is_internal_kind(c.kind))
                })
            })
            .filter(|&i| self.slots[i].state == SlotState::Active);
        self.seat.relayout(&self.layout);
        self.map_absolute();
    }

    /// The touch and tablet preferences resolved against the outputs that are on now (stage
    /// DS-117): a preference that names an output that is off, or none, leaves its device on the
    /// output absolute devices map to.
    fn map_absolute(&mut self) {
        let maps = self
            .absolute
            .iter()
            .map(|(identity, preference)| crate::input::AbsoluteMap {
                device: crate::input::device_key(identity),
                output: preference
                    .output
                    .as_ref()
                    .and_then(|name| self.slots.iter().position(|s| &s.name == name))
                    .filter(|&i| self.slots[i].state == SlotState::Active),
                preference: preference.clone(),
            })
            .collect();
        self.seat.set_absolute(maps);
    }

    fn signal(&self) {
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }

    fn queue(&mut self, ev: HostEvent) {
        self.queued.push(ev);
        self.signal();
    }

    /// The frame waiting on slot `s` goes out now, if the CRTC is free and the GPU allows.
    fn commit_waiting(&mut self, s: usize, now: Ns) {
        let slot = &mut self.slots[s];
        if !slot.crtc_free()
            || slot.state != SlotState::Active
            || !slot.waiting.as_ref().is_some_and(Waiting::ready)
        {
            return;
        }
        let Some(w) = slot.waiting.take() else {
            return;
        };
        self.commit_frame(s, w, now);
    }

    /// Commits a frame: framebuffer, fence, damage, and the cursor when it moved.
    fn commit_frame(&mut self, s: usize, w: Waiting, now: Ns) {
        let dev = self.dev.clone();
        let Some(fb) = self.slots[s].ring.get(w.buf).map(|b| b.buf.fb) else {
            self.slots[s].stats.discarded += 1;
            self.queue(HostEvent::Discarded {
                output: s,
                serial: w.serial,
            });
            return;
        };
        let blob = w.damage.as_ref().and_then(|d| dev.create_blob(d).ok());
        let mut req = AtomicRequest::new();
        req.flip(
            &self.slots[s].props,
            fb,
            w.fence.as_ref().map(|f| f.as_raw_fd()),
            blob,
        );
        self.slots[s].source_entries(&mut req);
        let next = self.slots[s].planes.next_overlays.clone();
        if !next.is_empty() || !self.slots[s].planes.committed_overlays.is_empty() {
            self.overlay_entries(s, &next, &mut req);
        }
        let carries_cursor = self.slots[s].cursor.dirty();
        if carries_cursor {
            self.slots[s].cursor_entries(&mut req);
        }
        let r = dev.commit(&req, CommitFlags::FLIP);
        if let Some(b) = blob {
            dev.destroy_blob(b);
        }
        if r.is_ok() {
            self.planes_committed(s, None);
        }
        let slot = &mut self.slots[s];
        match r {
            Ok(()) => {
                if w.fence.is_some() {
                    slot.stats.fenced += 1;
                } else {
                    slot.stats.after_completion += 1;
                }
                slot.stats.frames += 1;
                slot.pending = Some(Pending::Frame {
                    serial: w.serial,
                    buf: w.buf,
                });
                slot.retry_due = None;
                if carries_cursor {
                    let freed = slot.cursor.committed_now();
                    slot.cursor_due = None;
                    free_cursor_images(dev.as_ref(), freed);
                }
            }
            Err(e) if is_busy(&e) => {
                slot.stats.busy += 1;
                if slot.pending.is_none() {
                    slot.retry_due = Some(now + RETRY_NS);
                }
                slot.waiting = Some(w);
            }
            Err(e) => {
                slot.stats.failed += 1;
                self.stats.commit_errors += 1;
                if self.stats.commit_errors <= 8 {
                    eprintln!("lince-host-drm: {}: frame commit failed: {e}", slot.name);
                }
                slot.stats.discarded += 1;
                self.queue(HostEvent::Discarded {
                    output: s,
                    serial: w.serial,
                });
                self.queue(HostEvent::TargetReady { output: s });
            }
        }
    }

    /// A cursor-only commit, when the cursor moved and nothing else is in the kernel.
    fn commit_cursor(&mut self, s: usize, now: Ns) {
        let slot = &mut self.slots[s];
        slot.cursor_due = None;
        if self.stage_cursor
            || slot.state != SlotState::Active
            || !slot.crtc_free()
            || slot.waiting.is_some()
            || !slot.cursor.dirty()
        {
            return;
        }
        let mut req = AtomicRequest::new();
        slot.cursor_entries(&mut req);
        match self.dev.commit(&req, CommitFlags::FLIP) {
            Ok(()) => {
                slot.pending = Some(Pending::Cursor);
                let freed = slot.cursor.committed_now();
                slot.stats.cursor_commits += 1;
                free_cursor_images(self.dev.as_ref(), freed);
            }
            Err(e) if is_busy(&e) => {
                slot.stats.busy += 1;
                slot.cursor_due = Some(now + RETRY_NS);
            }
            Err(_) => slot.stats.failed += 1,
        }
    }

    /// Points each output's cursor at the pointer (the host's own, until the Stage drives it) and
    /// schedules cursor-only commits on outputs with nothing else going out.
    fn update_cursors(&mut self, now: Ns) {
        if !self.stage_cursor {
            let at = self.seat.located(&self.layout);
            for (i, slot) in self.slots.iter_mut().enumerate() {
                slot.cursor
                    .point_at(at.and_then(|(o, p)| (o == i).then_some(p)));
            }
        }
        for s in 0..self.slots.len() {
            self.schedule_cursor(s, now);
        }
    }

    fn schedule_cursor(&mut self, s: usize, now: Ns) {
        if self.stage_cursor {
            return;
        }
        let slot = &mut self.slots[s];
        if slot.state != SlotState::Active
            || !slot.cursor.dirty()
            || !slot.crtc_free()
            || slot.waiting.is_some()
            || slot.cursor_due.is_some()
        {
            return;
        }
        if now.saturating_sub(slot.last_vblank) > REPHASE_AFTER_NS
            && let Ok((_, ts)) = self.dev.vblank_time(slot.asg.crtc_index)
            && ts != 0
        {
            slot.last_vblank = ts;
        }
        slot.cursor_due = Some(cursor_commit_at(slot.last_vblank, slot.period_ns, now));
    }

    fn rearm_timer(&self) {
        let due = self
            .slots
            .iter()
            .flat_map(|s| [s.cursor_due, s.retry_due])
            .flatten()
            .min();
        arm(&self.timer, due);
    }

    fn read_flips(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        let mut flips = std::mem::take(&mut self.flips);
        flips.clear();
        if let Err(e) = self.dev.read_events(&mut flips) {
            eprintln!("lince-host-drm: reading DRM events: {e}");
        }
        for f in &flips {
            self.on_flip(*f, now, events);
        }
        self.flips = flips;
    }

    /// A commit took effect on a CRTC: the clock of its output, the buffer it freed, and whatever
    /// waited for the CRTC.
    fn on_flip(&mut self, f: FlipEvent, now: Ns, events: &mut Vec<HostEvent>) {
        let Some(s) = self
            .slots
            .iter()
            .position(|s| s.asg.crtc == f.crtc && s.state != SlotState::Off)
        else {
            return;
        };
        let slot = &mut self.slots[s];
        if f.ts != 0 {
            slot.last_vblank = slot.last_vblank.max(f.ts);
        }
        let frame_flipped = match slot.pending.take() {
            Some(Pending::Frame { serial, buf }) => {
                slot.stats.flips += 1;
                slot.front = Some(buf);
                events.push(HostEvent::Flip {
                    output: s,
                    serial,
                    ts: f.ts,
                });
                events.push(HostEvent::TargetReady { output: s });
                true
            }
            Some(Pending::Direct { serial, .. }) => {
                slot.stats.flips += 1;
                slot.front = None;
                events.push(HostEvent::Flip {
                    output: s,
                    serial,
                    ts: f.ts,
                });
                events.push(HostEvent::TargetReady { output: s });
                true
            }
            Some(Pending::CursorFrame { serial }) => {
                slot.stats.flips += 1;
                events.push(HostEvent::Flip {
                    output: s,
                    serial,
                    ts: f.ts,
                });
                false
            }
            Some(Pending::Overlays { serial }) => {
                slot.stats.flips += 1;
                events.push(HostEvent::Flip {
                    output: s,
                    serial,
                    ts: f.ts,
                });
                true
            }
            Some(Pending::Cursor) | Some(Pending::Modeset) => false,
            None => {
                slot.stats.stray_events += 1;
                false
            }
        };
        if frame_flipped {
            self.planes_flipped(s);
        }
        if self.slots[s].state != SlotState::Active {
            return;
        }
        self.commit_waiting(s, now);
        self.schedule_cursor(s, now);
    }

    fn on_session(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        let mut got = Vec::new();
        if let Err(e) = self.session.dispatch(&mut got) {
            eprintln!("lince-host-drm: seat: {e}");
        }
        for ev in got {
            match ev {
                SessionEvent::Paused => self.pause(now, events),
                SessionEvent::Resumed => self.resume(events),
            }
        }
    }

    /// The session lost the displays and input devices (C10, R3): frames in flight will never be
    /// shown, held keys and buttons are released to their holders, input is closed, and the
    /// pause is acknowledged.
    fn pause(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        if !self.active {
            return;
        }
        self.active = false;
        self.generation += 1;
        self.stats.pauses += 1;
        events.push(HostEvent::Session { active: false });
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if let Some(
                Pending::Frame { serial, .. }
                | Pending::Direct { serial, .. }
                | Pending::CursorFrame { serial }
                | Pending::Overlays { serial },
            ) = slot.pending.take()
            {
                slot.stats.discarded += 1;
                events.push(HostEvent::Discarded { output: i, serial });
            }
            if let Some(w) = slot.waiting.take() {
                slot.stats.discarded += 1;
                events.push(HostEvent::Discarded {
                    output: i,
                    serial: w.serial,
                });
            }
            slot.acquired = None;
            slot.cursor_due = None;
            slot.retry_due = None;
            if slot.state != SlotState::Off {
                if slot.state == SlotState::Active {
                    events.push(HostEvent::Presentable {
                        output: i,
                        presentable: false,
                    });
                }
                slot.state = SlotState::Paused;
            }
        }
        for r in &mut self.render_done {
            *r = None;
        }
        for i in 0..self.slots.len() {
            self.planes_lost(i);
        }
        self.seat.release_all(&self.layout, now, events);
        if let Some(i) = &mut self.input {
            i.suspend();
        }
        self.session.ack_pause();
    }

    /// The session is back: input reopens and a forced probe starts the mode sets.
    fn resume(&mut self, events: &mut Vec<HostEvent>) {
        if self.active {
            return;
        }
        self.active = true;
        self.generation += 1;
        self.stats.resumes += 1;
        events.push(HostEvent::Session { active: true });
        if let Some(i) = &mut self.input
            && let Err(e) = i.resume()
        {
            eprintln!("lince-host-drm: input did not resume: {e}");
        }
        self.start_probe(true);
    }

    fn start_probe(&mut self, resume: bool) {
        let id = self.worker.id();
        self.stats.probes += 1;
        let resume = resume || self.probe_job.is_some_and(|(_, r)| r);
        self.probe_job = Some((id, resume));
        self.worker.send(Job::Probe { id, force: true });
    }

    fn on_worker(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        self.worker.drain_wake();
        while let Some(done) = self.worker.try_recv() {
            match done {
                Done::Probed { id, result } => {
                    let Some((pid, resume)) = self.probe_job else {
                        continue;
                    };
                    if pid != id {
                        continue;
                    }
                    self.probe_job = None;
                    if !self.active {
                        continue;
                    }
                    match result {
                        Ok(snap) => self.reconcile(snap, resume, events),
                        Err(e) => eprintln!("lince-host-drm: probing the outputs failed: {e}"),
                    }
                }
                Done::Committed { id, result } => self.modeset_done(id, result, now, events),
            }
        }
    }

    /// The outputs after a probe: unplugged ones go off, new ones take free slots, and on resume
    /// every live one is set again. One mode set carries it all.
    fn reconcile(&mut self, snap: KmsSnapshot, resume: bool, events: &mut Vec<HostEvent>) {
        self.snapshot = snap;
        let wanted = self.wanted_connectors();
        let mut changed_layout = false;
        let mut off_req = AtomicRequest::new();
        for i in 0..self.slots.len() {
            let gone =
                self.slots[i].state != SlotState::Off && !wanted.contains(&self.slots[i].connector);
            if !gone {
                continue;
            }
            let slot = &mut self.slots[i];
            if let Some(
                Pending::Frame { serial, .. }
                | Pending::Direct { serial, .. }
                | Pending::CursorFrame { serial }
                | Pending::Overlays { serial },
            ) = slot.pending.take()
            {
                events.push(HostEvent::Discarded { output: i, serial });
            }
            if let Some(w) = slot.waiting.take() {
                events.push(HostEvent::Discarded {
                    output: i,
                    serial: w.serial,
                });
            }
            if slot.state == SlotState::Active {
                events.push(HostEvent::Presentable {
                    output: i,
                    presentable: false,
                });
            }
            off_req.disable_output(&slot.props);
            slot.state = SlotState::Off;
            slot.acquired = None;
            changed_layout = true;
        }
        let keep: Vec<Assignment> = self
            .slots
            .iter()
            .filter(|s| s.state != SlotState::Off)
            .map(|s| s.asg)
            .collect();
        let mut enable: Vec<usize> = if resume {
            (0..self.slots.len())
                .filter(|&i| self.slots[i].state != SlotState::Off)
                .collect()
        } else {
            Vec::new()
        };
        for i in 0..self.slots.len() {
            let turned = self.slots[i].state != SlotState::Off && self.slots[i].adopt_quarter();
            if self.slots[i].state == SlotState::Off || enable.contains(&i) {
                continue;
            }
            if turned {
                enable.push(i);
            }
            let Some(conn) = self.snapshot.connector(self.slots[i].connector) else {
                continue;
            };
            let oc = self.cfg.output(&conn.name);
            if let Some((mi, _)) = select_mode(&conn.modes, oc.mode.as_ref())
                && conn.modes[mi] != self.slots[i].mode
            {
                self.slots[i].mode = conn.modes[mi].clone();
                self.slots[i].mode_label = conn.modes[mi].label();
                self.slots[i].period_ns = conn.modes[mi].period_ns();
                if !turned {
                    enable.push(i);
                }
            }
        }
        let id = self.worker.id();
        let new: Vec<u32> = wanted
            .iter()
            .copied()
            .filter(|c| {
                !self
                    .slots
                    .iter()
                    .any(|s| s.state != SlotState::Off && s.connector == *c)
            })
            .collect();
        let asgs = assign(&self.snapshot, &new, &keep);
        for a in asgs.into_iter().flatten() {
            let is_free = |i: &usize| self.slots[*i].state == SlotState::Off && !enable.contains(i);
            let Some(free) = (0..self.slots.len())
                .filter(is_free)
                .find(|&i| self.slots[i].connector == a.connector)
                .or_else(|| (0..self.slots.len()).find(is_free))
            else {
                self.stats.ignored_connectors += 1;
                eprintln!(
                    "lince-host-drm: connector {} is not shown: the Stage's outputs are fixed at start and none is free (H-05)",
                    a.connector
                );
                continue;
            };
            match self.make_slot(a) {
                Ok(mut s) => {
                    self.retire_ring(free, Some(id));
                    s.completed = self.slots[free].completed;
                    s.stats = self.slots[free].stats;
                    self.slots[free].cursor.destroy(self.dev.as_ref());
                    self.slots[free] = s;
                    enable.push(free);
                    changed_layout = true;
                }
                Err(e) => eprintln!("lince-host-drm: connector {} left off: {e}", a.connector),
            }
        }
        if enable.is_empty() && off_req.is_empty() {
            if changed_layout {
                self.rebuild_layout();
            }
            return;
        }
        let (mut req, blobs, enabled) = if enable.is_empty() {
            (AtomicRequest::new(), Vec::new(), Vec::new())
        } else {
            match self.prepare_enable(&enable, resume, Some(id)) {
                Ok((req, blobs)) => (req, blobs, enable),
                Err(e) => {
                    eprintln!("lince-host-drm: outputs could not be enabled: {e}");
                    for &i in &enable {
                        self.slots[i].state = SlotState::Off;
                    }
                    (AtomicRequest::new(), Vec::new(), Vec::new())
                }
            }
        };
        req.merge(&off_req);
        if req.is_empty() {
            self.rebuild_layout();
            return;
        }
        for &i in &enabled {
            let slot = &mut self.slots[i];
            if slot.state == SlotState::Active {
                events.push(HostEvent::Presentable {
                    output: i,
                    presentable: false,
                });
            }
            slot.state = SlotState::Modesetting { job: id };
            slot.acquired = None;
            slot.cursor.forget();
            if let Some(w) = slot.waiting.take() {
                slot.stats.discarded += 1;
                events.push(HostEvent::Discarded {
                    output: i,
                    serial: w.serial,
                });
            }
            let p = &mut slot.planes;
            let mut gone: Vec<u64> = p.committed_overlays.drain(..).map(|u| u.buffer).collect();
            gone.extend(p.committed_direct.take());
            p.release_on_flip.extend(gone);
            p.next_direct = None;
            p.next_overlays.clear();
        }
        self.modesets.push(ModesetJob {
            id,
            slots: enabled,
            blobs,
            generation: self.generation,
        });
        self.worker.send(Job::Commit {
            id,
            req,
            flags: CommitFlags::MODESET,
        });
        self.rebuild_layout();
    }

    /// A mode set came back: its outputs are presentable, with every buffer's contents void.
    fn modeset_done(
        &mut self,
        id: u64,
        result: io::Result<()>,
        now: Ns,
        events: &mut Vec<HostEvent>,
    ) {
        let Some(k) = self.modesets.iter().position(|m| m.id == id) else {
            return;
        };
        let job = self.modesets.swap_remove(k);
        for b in &job.blobs {
            self.dev.destroy_blob(*b);
        }
        for r in &mut self.retired {
            if r.after_job == Some(id) {
                r.after_job = None;
            }
        }
        if job.generation != self.generation || !self.active {
            return;
        }
        let mut shown_again = Vec::new();
        match result {
            Ok(()) => {
                for &i in &job.slots {
                    let slot = &mut self.slots[i];
                    if slot.state != (SlotState::Modesetting { job: id }) {
                        continue;
                    }
                    shown_again.push(i);
                    slot.state = SlotState::Active;
                    slot.front = Some(slot.front.filter(|&f| f < slot.ring.len()).unwrap_or(0));
                    slot.pending = None;
                    slot.forget_contents();
                    let freed = slot.cursor.committed_now();
                    if slot.asked.turned() {
                        slot.cursor.forget();
                    }
                    slot.stats.modesets += 1;
                    if let Ok((_, ts)) = self.dev.vblank_time(slot.asg.crtc_index) {
                        slot.last_vblank = slot.last_vblank.max(ts);
                    }
                    free_cursor_images(self.dev.as_ref(), freed);
                    self.planes_flipped(i);
                }
            }
            Err(e) => {
                eprintln!("lince-host-drm: a mode set failed: {e}");
                for &i in &job.slots {
                    if self.slots[i].state == (SlotState::Modesetting { job: id }) {
                        self.slots[i].state = SlotState::Off;
                    }
                }
            }
        }
        let changed = self.rebuild_descs();
        for i in shown_again {
            if changed.contains(&i) {
                events.push(HostEvent::OutputChanged { output: i });
            }
            events.push(HostEvent::Presentable {
                output: i,
                presentable: true,
            });
        }
        self.rebuild_layout();
        self.update_cursors(now);
    }

    fn on_hotplug(&mut self) {
        let changed = self.hotplug.as_mut().is_some_and(|h| h.drain());
        if changed && self.active {
            self.stats.hotplugs += 1;
            self.start_probe(false);
        }
    }

    fn on_input(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        let Some(input) = &mut self.input else {
            return;
        };
        let mut raw = std::mem::take(&mut self.raw_input);
        raw.clear();
        if let Err(e) = input.dispatch(&mut raw) {
            eprintln!("lince-host-drm: input: {e}");
        }
        if !self.active {
            self.raw_input = raw;
            return;
        }
        let mut actions = Vec::new();
        for ev in &raw {
            self.seat.handle(ev, &self.layout, events, &mut actions);
        }
        self.raw_input = raw;
        for a in actions {
            match a {
                SeatAction::SwitchVt(vt) => {
                    if let Err(e) = self.session.switch_vt(vt) {
                        eprintln!("lince-host-drm: switching to virtual terminal {vt}: {e}");
                    }
                }
                SeatAction::Exit => {
                    eprintln!("lince-host-drm: Ctrl+Alt+Backspace: the Program is asked to end")
                }
            }
        }
        self.update_cursors(now);
    }

    fn on_timer(&mut self, now: Ns) {
        let mut b = [0u8; 8];
        let _ = rustix::io::read(&self.timer, &mut b);
        for s in 0..self.slots.len() {
            if self.slots[s].retry_due.is_some_and(|t| t <= now) {
                self.slots[s].retry_due = None;
                self.commit_waiting(s, now);
            }
            if self.slots[s].cursor_due.is_some_and(|t| t <= now) {
                self.commit_cursor(s, now);
            }
        }
    }

    /// The Stage's cursor for output `o` (P-6): a move, a hide or a new image with its position.
    /// From the first one on, the Stage drives the cursor and the host's own stops (H-08).
    fn apply_cursor(&mut self, o: OutputId, cursor: &CursorUpdate) {
        if matches!(cursor, CursorUpdate::Unchanged) {
            return;
        }
        self.stage_cursor = true;
        let dev = self.dev.clone();
        let Some(slot) = self.slots.get_mut(o) else {
            return;
        };
        slot.cursor_due = None;
        match cursor {
            CursorUpdate::Unchanged => {}
            CursorUpdate::Move { x, y } => {
                slot.cursor.point_at(Some([f64::from(*x), f64::from(*y)]))
            }
            CursorUpdate::Hide => slot.cursor.point_at(None),
            CursorUpdate::Image {
                width,
                height,
                hotspot,
                argb,
                x,
                y,
            } => {
                if let Err(e) = slot
                    .cursor
                    .set_image(dev.as_ref(), *width, *height, *hotspot, argb)
                {
                    eprintln!("lince-host-drm: {}: cursor image: {e}", slot.name);
                }
                slot.cursor.point_at(Some([f64::from(*x), f64::from(*y)]));
            }
        }
    }

    /// Asks the seat for another virtual terminal.
    pub fn switch_vt(&mut self, vt: u32) -> io::Result<()> {
        self.session.switch_vt(vt)
    }

    /// The pointer: the output under it and the point there in device px.
    pub fn pointer(&self) -> Option<(OutputId, [f64; 2])> {
        self.seat.located(&self.layout)
    }

    /// The device as last probed.
    pub fn snapshot(&self) -> &KmsSnapshot {
        &self.snapshot
    }

    /// Whether output `o` shows frames now.
    pub fn presentable(&self, o: OutputId) -> bool {
        self.active
            && self
                .slots
                .get(o)
                .is_some_and(|s| s.state == SlotState::Active)
    }

    /// The pixels of output `o`'s acquired target, for an allocator with CPU access (the check
    /// tool paints its frames): bytes, pitch, width, height.
    pub fn acquired_pixels(&mut self, o: OutputId) -> Option<(&mut [u8], u32, u32, u32)> {
        let slot = self.slots.get(o)?;
        let b = &slot.ring.get(slot.acquired?)?.buf;
        let (w, h) = (b.width, b.height);
        let (bytes, pitch) = self.alloc.pixels(b)?;
        Some((bytes, pitch, w, h))
    }

    /// The vblank time of output `o`'s last flip.
    pub fn last_vblank(&self, o: OutputId) -> Option<Ns> {
        self.slots.get(o).map(|s| s.last_vblank)
    }
}

impl Host for DrmHost {
    fn outputs(&self) -> &[OutputDesc] {
        &self.descs
    }

    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.epoll.as_fd()]
    }

    fn target_formats(&self) -> Vec<TargetFormat> {
        self.alloc.target_formats()
    }

    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget> {
        if !self.active {
            return None;
        }
        let slot = self.slots.get_mut(o)?;
        if slot.state != SlotState::Active {
            return None;
        }
        let (buf, age) = match slot.acquired {
            Some(b) => {
                let last = slot.ring[b].last_frame;
                let age = if last == 0 {
                    0
                } else {
                    (slot.frame_no + 1 - last).min(255) as u8
                };
                (b, age)
            }
            None => slot.pick_buffer()?,
        };
        slot.acquired = Some(buf);
        let image = self.alloc.target(&slot.ring[buf].buf, buf as u32, age);
        Some(AcquiredTarget { image, wait: None })
    }

    fn render_done(&mut self, o: OutputId, serial: u64, fence: BorrowedFd<'_>) {
        if let (Some(slot), Ok(fd)) = (self.render_done.get_mut(o), fence.try_clone_to_owned()) {
            *slot = Some((serial, fd));
        }
    }

    fn present(&mut self, o: OutputId, frame: PresentInfo, damage: &Region, cursor: CursorUpdate) {
        let now = now_ns();
        let fence = match self.render_done.get_mut(o).and_then(Option::take) {
            Some((serial, fd)) if serial == frame.serial => Some(fd),
            _ => None,
        };
        self.apply_cursor(o, &cursor);
        let active = self.active;
        let Some(slot) = self.slots.get_mut(o) else {
            return;
        };
        let buf = frame.target.index as usize;
        if !active
            || slot.state != SlotState::Active
            || slot.acquired != Some(buf)
            || buf >= slot.ring.len()
        {
            if slot.acquired == Some(buf) {
                slot.acquired = None;
            }
            slot.stats.discarded += 1;
            self.queue(HostEvent::Discarded {
                output: o,
                serial: frame.serial,
            });
            return;
        }
        slot.acquired = None;
        slot.frame_no += 1;
        slot.ring[buf].last_frame = slot.frame_no;
        slot.ring[buf].last_serial = frame.serial;
        let (w, h) = slot.picture();
        let damage_bytes = if damage.is_full() || damage.is_empty() {
            None
        } else {
            let rects: Vec<[i32; 4]> = damage
                .rects()
                .iter()
                .map(|d| [d.rect.x0, d.rect.y0, d.rect.x1, d.rect.y1])
                .collect();
            damage_clips(&rects, (w, h))
        };
        let waiting = Waiting {
            serial: frame.serial,
            buf,
            damage: damage_bytes,
            completed: fence.is_none(),
            fence,
        };
        if !slot.crtc_free() || slot.waiting.is_some() {
            if let Some(old) = slot.waiting.replace(waiting) {
                slot.stats.discarded += 1;
                self.queue(HostEvent::Discarded {
                    output: o,
                    serial: old.serial,
                });
            }
            return;
        }
        self.commit_frame(o, waiting, now);
        self.rearm_timer();
    }

    fn present_cursor(
        &mut self,
        o: OutputId,
        serial: u64,
        _target_vblank: Ns,
        cursor: CursorUpdate,
    ) -> bool {
        self.apply_cursor(o, &cursor);
        let active = self.active;
        let Some(slot) = self.slots.get_mut(o) else {
            return false;
        };
        if !active
            || slot.state != SlotState::Active
            || !slot.cursor.exists()
            || !slot.crtc_free()
            || slot.waiting.is_some()
        {
            return false;
        }
        let mut req = AtomicRequest::new();
        slot.cursor_entries(&mut req);
        match self.dev.commit(&req, CommitFlags::FLIP) {
            Ok(()) => {
                slot.pending = Some(Pending::CursorFrame { serial });
                slot.stats.cursor_commits += 1;
                let freed = slot.cursor.committed_now();
                free_cursor_images(self.dev.as_ref(), freed);
                true
            }
            Err(e) => {
                if !is_busy(&e) {
                    slot.stats.failed += 1;
                } else {
                    slot.stats.busy += 1;
                }
                false
            }
        }
    }

    fn has_cursor_plane(&self, o: OutputId) -> bool {
        self.slots.get(o).is_some_and(|s| s.cursor.exists())
    }

    fn plan_planes(
        &mut self,
        o: OutputId,
        candidates: &[lince_stage::host::PlaneCandidate<'_>],
    ) -> lince_stage::host::PlanePlan {
        let ours: Vec<planes::PlaneCandidate<'_>> = candidates
            .iter()
            .map(|c| planes::PlaneCandidate {
                buffer: c.buffer,
                dmabuf: c.dmabuf,
                src: c.src,
                dst: c.dst,
                opaque: c.opaque,
            })
            .collect();
        let ours = if self
            .slots
            .get(o)
            .is_some_and(|s| s.magnified() || s.asked.turned())
        {
            Vec::new()
        } else {
            ours
        };
        let plan = DrmHost::plan_planes(self, o, &ours);
        if let Some(slot) = self.slots.get_mut(o) {
            slot.planes.next_tearing =
                plan.direct.is_some() && candidates.first().is_some_and(|c| c.tearing);
            if plan.direct.is_none() {
                slot.planes.async_refused = false;
            }
        }
        lince_stage::host::PlanePlan {
            direct: plan.direct,
            overlays: plan.overlays,
        }
    }

    fn scanout_tranche(&self, o: OutputId) -> Option<lince_stage::host::ScanoutTranche> {
        let slot = self.slots.get(o).filter(|s| s.state == SlotState::Active)?;
        let plane = self.snapshot.plane(slot.asg.primary)?;
        let formats: Vec<(u32, Vec<u64>)> = if plane.in_formats.is_empty() {
            plane
                .formats
                .iter()
                .map(|&f| (f, vec![crate::kms::formats::MOD_INVALID]))
                .collect()
        } else {
            plane
                .in_formats
                .iter()
                .map(|f| (f.fourcc, f.modifiers.clone()))
                .collect()
        };
        Some(lince_stage::host::ScanoutTranche {
            device: rustix::fs::makedev(self.node.0, self.node.1),
            formats,
        })
    }

    fn present_direct(
        &mut self,
        o: OutputId,
        serial: u64,
        _target_vblank: Ns,
        cursor: CursorUpdate,
    ) -> bool {
        DrmHost::present_direct(self, o, serial, cursor)
    }

    fn present_overlays(
        &mut self,
        o: OutputId,
        serial: u64,
        _target_vblank: Ns,
        cursor: CursorUpdate,
    ) -> bool {
        DrmHost::present_overlays(self, o, serial, cursor)
    }

    fn take_released(&mut self, o: OutputId) -> Vec<u64> {
        DrmHost::take_released(self, o)
    }

    fn forget_buffer(&mut self, buffer: u64) {
        DrmHost::forget_buffer(self, buffer);
    }

    fn switch_session(&mut self, vt: u32) {
        if let Err(e) = self.session.switch_vt(vt) {
            eprintln!("lince-host-drm: switching to virtual terminal {vt}: {e}");
        }
    }

    /// The pointer is the seat's own point in the outputs' plane: it goes where the Stage asks
    /// (stage DS-113), when that output is on.
    fn warp_pointer(&mut self, o: OutputId, pos: [f64; 2]) -> bool {
        match self.layout.output(o) {
            Some(out) => {
                let s = out.scale.max(1e-6);
                self.seat.pointer = [out.origin[0] + pos[0] / s, out.origin[1] + pos[1] / s];
                self.seat.relayout(&self.layout);
                true
            }
            None => false,
        }
    }

    /// Where the layout puts the output (stage DS-114).
    fn output_origin(&self, o: OutputId) -> Option<[f64; 2]> {
        self.layout.output(o).map(|out| out.origin)
    }

    /// Touch screens' and tablets' preferences, applied from the next event (stage DS-117).
    fn set_absolute_preferences(&mut self, prefs: &lince_stage::host::AbsolutePreferences) {
        self.absolute = prefs.clone();
        self.map_absolute();
    }

    /// The touch screens and tablets libinput has now, at start and after every hot-plug (the
    /// seat keeps the list from libinput's device events).
    fn absolute_devices(&self) -> Option<Vec<lince_stage::host::AbsoluteDevice>> {
        Some(self.seat.absolute_devices())
    }

    fn set_magnification(&mut self, o: OutputId, factor: f32) -> Result<(), String> {
        self.magnify_output(o, factor)
    }

    fn output_modes(&self, o: OutputId) -> Vec<lince_stage::host::OutputMode> {
        self.offered_modes(o)
    }

    fn set_output_mode(
        &mut self,
        o: OutputId,
        width: u32,
        height: u32,
        refresh_mhz: u32,
    ) -> Result<(), String> {
        self.change_mode(o, width, height, refresh_mhz)
    }

    fn output_state(&self, o: OutputId) -> Option<lince_stage::host::OutputState> {
        self.state_of(o)
    }

    fn change_output(
        &mut self,
        o: OutputId,
        change: lince_stage::host::OutputChange,
    ) -> Result<(), String> {
        self.change(o, change)
    }

    fn set_leds(&mut self, caps: bool, num: bool, scroll: bool) {
        if let Some(i) = &mut self.input {
            i.set_leds(caps, num, scroll);
        }
    }

    fn vblank_time(&self, o: OutputId) -> Option<Ns> {
        let slot = self.slots.get(o)?;
        if !self.active || slot.state != SlotState::Active {
            return None;
        }
        self.dev
            .vblank_time(slot.asg.crtc_index)
            .ok()
            .map(|(_, ts)| ts)
            .filter(|&ts| ts != 0)
    }

    fn frame_completed(&mut self, o: OutputId, serial: u64, _t_done: Ns) {
        let now = now_ns();
        let Some(slot) = self.slots.get_mut(o) else {
            return;
        };
        slot.completed = slot.completed.max(serial);
        if let Some(w) = slot.waiting.as_mut()
            && w.serial <= serial
        {
            w.completed = true;
        }
        self.commit_waiting(o, now);
        self.release_retired();
        self.rearm_timer();
    }

    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        let mut b = [0u8; 8];
        let _ = rustix::io::read(&self.wake, &mut b);
        events.append(&mut self.queued);
        self.on_session(now, events);
        if self.active {
            self.read_flips(now, events);
        } else {
            let mut stale = Vec::new();
            let _ = self.dev.read_events(&mut stale);
        }
        self.on_hotplug();
        self.on_worker(now, events);
        self.on_input(now, events);
        self.on_timer(now);
        self.release_retired();
        self.rearm_timer();
    }

    fn take_keymap(&mut self) -> Option<String> {
        self.keymap.take()
    }

    fn describe(&self) -> serde_json::Value {
        let outputs: Vec<serde_json::Value> = self
            .slots
            .iter()
            .map(|s| {
                serde_json::json!({
                    "name": s.name,
                    "connector": s.connector,
                    "crtc": s.asg.crtc,
                    "primary_plane": s.asg.primary,
                    "cursor_plane": s.asg.cursor,
                    "mode": s.mode_label,
                    "period_ns": s.period_ns,
                    "vrr": s.vrr,
                    "scale": s.scale,
                    "turn": format!("{:?}", s.asked.shown()),
                    "ring": s.ring.len(),
                    "modifier": s.ring.first().map(|b| modifier_name(b.buf.modifier)),
                    "cursor": s.cursor.exists(),
                    "state": format!("{:?}", s.state),
                })
            })
            .collect();
        serde_json::json!({
            "host": "drm",
            "device": self.path.display().to_string(),
            "node": [self.node.0, self.node.1],
            "driver": self.snapshot.driver,
            "allocator": self.alloc.name(),
            "seat": self.session.seat_name(),
            "outputs": outputs,
        })
    }

    fn stats(&self) -> serde_json::Value {
        serde_json::json!({
            "host": self.stats,
            "input": self.seat.counts,
            "outputs": self.slots.iter().map(|s| serde_json::json!({ "name": s.name, "stats": s.stats })).collect::<Vec<_>>(),
            "gpu_floor": crate::floor::read(&self.sys, self.node).map(|f| f.record()),
        })
    }
}

impl Drop for DrmHost {
    fn drop(&mut self) {
        let dev = self.dev.clone();
        for s in 0..self.slots.len() {
            self.retire_ring(s, None);
            self.slots[s].cursor.destroy(dev.as_ref());
        }
        for r in std::mem::take(&mut self.retired) {
            self.alloc.release(dev.as_ref(), r.buf);
        }
        for (_, f) in self.client_fbs.drain() {
            dev.remove_fb(f.fb);
        }
    }
}

/// The output that shows frame events, and its next vblank (for the check tool's pacing).
pub fn next_vblank_of(host: &DrmHost, o: OutputId, now: Ns) -> Option<Ns> {
    let s = host.slots.get(o)?;
    Some(next_vblank(s.last_vblank, s.period_ns, now))
}
