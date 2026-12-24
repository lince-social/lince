use super::Stage;
use super::input::{AxisFrame, ProgramEv, ProgramInput};
use crate::host::Host;
use crate::input::route::Target;
use crate::surfaces::{CaptureDst, CaptureEvent, CaptureFailure, CaptureTarget, ShmWrite};
use crate::time::{NS_PER_SEC, Ns, now_ns};
use lince_wire::{Keysym, Mods, WindowId, button};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub const GUEST_SESSION: u64 = 1 << 62;
pub const GUEST_FRAME: u64 = 1 << 62;
pub const MAX_RATE_HZ: u32 = 10;
pub const MAX_LIFETIME: Ns = 2 * 3600 * NS_PER_SEC;
pub const MIN_LIFETIME: Ns = NS_PER_SEC;
pub const HOST_WINS: Ns = 500_000_000;
pub const REFRESH: Ns = 2 * NS_PER_SEC;
pub const MAX_GUESTS: usize = 5;
pub const MAX_GUEST_KEY: usize = 512;
pub const MAX_PICTURE: [u32; 2] = [1280, 1080];
const MAX_HELD_KEYS: usize = 16;
const MAX_HELD_BUTTONS: usize = 8;
const LAST_BUTTON: u32 = 0x117;
const LAST_KEYSYM: Keysym = 0x1fff_ffff;

#[derive(Clone, Default)]
pub struct GuestFeed(Arc<Feed>);

#[derive(Default)]
struct Feed {
    live: Arc<AtomicBool>,
    picture: Mutex<Picture>,
    frames: AtomicU64,
    bytes: AtomicU64,
}

#[derive(Default)]
struct Picture {
    size: [u32; 2],
    rgbx: Vec<u8>,
    done: u64,
    taken: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestPicture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for GuestFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuestFeed")
            .field("live", &self.live())
            .field("frames", &self.frames())
            .finish()
    }
}

impl GuestFeed {
    pub fn new() -> GuestFeed {
        GuestFeed::default()
    }

    pub fn live(&self) -> bool {
        self.0.live.load(Ordering::Acquire)
    }

    pub fn same(&self, other: &GuestFeed) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn live_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0.live)
    }

    pub fn frames(&self) -> u64 {
        self.0.frames.load(Ordering::Relaxed)
    }

    pub fn bytes(&self) -> u64 {
        self.0.bytes.load(Ordering::Relaxed)
    }

    pub fn take(&self) -> Option<GuestPicture> {
        if !self.live() {
            return None;
        }
        let mut p = self
            .0
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if p.done == p.taken || p.size[0] == 0 || p.size[1] == 0 {
            return None;
        }
        p.taken = p.done;
        let mut rgba = p.rgbx.clone();
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Some(GuestPicture {
            width: p.size[0],
            height: p.size[1],
            rgba,
        })
    }

    fn start(&self) {
        let mut p = self
            .0
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *p = Picture::default();
        drop(p);
        self.0.live.store(true, Ordering::Release);
    }

    fn end(&self) {
        self.0.live.store(false, Ordering::Release);
        let mut p = self
            .0
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *p = Picture::default();
    }

    fn resize(&self, size: [u32; 2]) {
        let mut p = self
            .0
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        p.size = size;
        p.rgbx = vec![0; size[0] as usize * size[1] as usize * 4];
    }

    fn published(&self) {
        let mut p = self
            .0
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        p.done += 1;
        let bytes = p.rgbx.len() as u64;
        drop(p);
        self.0.frames.fetch_add(1, Ordering::Relaxed);
        self.0.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    fn writer(&self) -> ShmWrite {
        let feed = Arc::clone(&self.0);
        Arc::new(move |r: [i32; 4], src: &[u8], stride: usize| {
            if !feed.live.load(Ordering::Acquire) {
                return false;
            }
            let mut p = feed.picture.lock().unwrap_or_else(PoisonError::into_inner);
            let [bw, bh] = p.size;
            let [x, y, w, h] = r;
            if x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > bw as i32 || y + h > bh as i32 {
                return false;
            }
            let row = w as usize * 4;
            for k in 0..h as usize {
                let Some(line) = src.get(k * stride..k * stride + row) else {
                    return false;
                };
                let to = ((y as usize + k) * bw as usize + x as usize) * 4;
                p.rgbx[to..to + row].copy_from_slice(line);
            }
            true
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuestEvent {
    Motion {
        at: [f32; 2],
    },
    Button {
        at: [f32; 2],
        button: u32,
        pressed: bool,
    },
    Axis {
        at: [f32; 2],
        steps: [f32; 2],
    },
    Key {
        keysym: Keysym,
        mods: Mods,
        pressed: bool,
    },
}

impl GuestEvent {
    pub fn valid(&self) -> bool {
        let unit = |at: &[f32; 2]| at.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v));
        match self {
            GuestEvent::Motion { at } => unit(at),
            GuestEvent::Button { at, button, .. } => {
                unit(at) && (button::LEFT..=LAST_BUTTON).contains(button)
            }
            GuestEvent::Axis { at, steps } => {
                unit(at)
                    && steps.iter().all(|s| s.is_finite() && s.abs() <= 10.0)
                    && steps.iter().any(|s| *s != 0.0)
            }
            GuestEvent::Key { keysym, mods, .. } => {
                (1..=LAST_KEYSYM).contains(keysym)
                    && mods.0 & !(Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER) == 0
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestRefusal {
    NotShared,
    NotGranted,
    NotFocused,
    HostActive,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestError {
    NoWindow,
    NotShared,
    TooManyGuests,
    InvalidGuest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Withdrawal {
    Revoked,
    SessionLocked,
    CallEnded,
    WindowGone,
    Expired,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuestCounts {
    pub applied: u64,
    pub not_shared: u64,
    pub not_granted: u64,
    pub not_focused: u64,
    pub host_active: u64,
    pub invalid: u64,
    pub frames: u64,
    pub withdrawn: u64,
    pub last_withdrawal: Option<Withdrawal>,
}

impl GuestCounts {
    pub fn refused(&self) -> u64 {
        self.not_shared + self.not_granted + self.not_focused + self.host_active + self.invalid
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GuestShare {
    pub window: WindowId,
    pub rate_hz: u32,
    pub since: Ns,
    pub until: Ns,
    pub size: [u32; 2],
    pub frames: u64,
    pub bytes: u64,
    pub guests: Vec<Arc<str>>,
}

#[derive(Default)]
pub(crate) struct Guests {
    shares: Vec<Share>,
    counts: GuestCounts,
    host_input_at: Option<Ns>,
    next_frame: u64,
    next_session: u64,
}

struct Share {
    window: WindowId,
    feed: GuestFeed,
    rate_hz: u32,
    since: Ns,
    until: Ns,
    session: u64,
    size: [u32; 2],
    frame: Option<(u64, bool)>,
    asked_at: Ns,
    shown_at: Option<Ns>,
    guests: Vec<Guest>,
}

struct Guest {
    key: Arc<str>,
    keys: Vec<u32>,
    buttons: Vec<u32>,
}

fn picture_size(rect: [f32; 4]) -> Option<[u32; 2]> {
    let (w, h) = (rect[2], rect[3]);
    if !(w.is_finite() && h.is_finite()) || w < 1.0 || h < 1.0 {
        return None;
    }
    let s = (MAX_PICTURE[0] as f32 / w)
        .min(MAX_PICTURE[1] as f32 / h)
        .min(1.0);
    let width = ((w * s).round() as u32).clamp(1, MAX_PICTURE[0]);
    let height = ((h * width as f32 / w).round() as u32).clamp(1, MAX_PICTURE[1]);
    Some([width, height])
}

fn valid_guest(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_GUEST_KEY && !key.chars().any(char::is_control)
}

impl<H: Host> Stage<H> {
    fn guest_root(&self, window: WindowId) -> Option<(u64, [f32; 4])> {
        let win = self
            .surfaces
            .windows
            .get(window as usize)
            .filter(|w| w.mapped)?;
        let t = win.tree.first()?;
        Some((t.surface, [t.offset[0], t.offset[1], t.size[0], t.size[1]]))
    }

    pub fn grant_guest_media(
        &mut self,
        window: WindowId,
        feed: GuestFeed,
        rate_hz: u32,
        lifetime: Ns,
    ) -> Result<u32, GuestError> {
        if self.guest_root(window).is_none() {
            return Err(GuestError::NoWindow);
        }
        if let Some(k) = self.guests.shares.iter().position(|s| s.window == window) {
            self.end_share(k, Withdrawal::Revoked);
        }
        let rate_hz = rate_hz.clamp(1, MAX_RATE_HZ);
        let now = now_ns();
        self.guests.next_session += 1;
        feed.start();
        self.guests.shares.push(Share {
            window,
            feed,
            rate_hz,
            since: now,
            until: now.saturating_add(lifetime.clamp(MIN_LIFETIME, MAX_LIFETIME)),
            session: GUEST_SESSION | self.guests.next_session,
            size: [0, 0],
            frame: None,
            asked_at: 0,
            shown_at: None,
            guests: Vec::new(),
        });
        self.arm_dirty(now);
        Ok(rate_hz)
    }

    pub fn revoke_guest_media(&mut self, window: WindowId) -> bool {
        match self.guests.shares.iter().position(|s| s.window == window) {
            Some(k) => {
                self.end_share(k, Withdrawal::Revoked);
                true
            }
            None => false,
        }
    }

    pub fn grant_guest_input(&mut self, window: WindowId, guest: &str) -> Result<(), GuestError> {
        if !valid_guest(guest) {
            return Err(GuestError::InvalidGuest);
        }
        let share = self
            .guests
            .shares
            .iter_mut()
            .find(|s| s.window == window)
            .ok_or(GuestError::NotShared)?;
        if share.guests.iter().any(|g| &*g.key == guest) {
            return Ok(());
        }
        if share.guests.len() >= MAX_GUESTS {
            return Err(GuestError::TooManyGuests);
        }
        share.guests.push(Guest {
            key: guest.into(),
            keys: Vec::new(),
            buttons: Vec::new(),
        });
        Ok(())
    }

    pub fn revoke_guest_input(&mut self, window: WindowId, guest: &str) -> bool {
        let Some(share) = self.guests.shares.iter_mut().find(|s| s.window == window) else {
            return false;
        };
        let Some(k) = share.guests.iter().position(|g| &*g.key == guest) else {
            return false;
        };
        let g = share.guests.remove(k);
        self.release_guest(window, &g);
        true
    }

    pub fn withdraw_guest_grants(&mut self, why: Withdrawal) -> usize {
        let n = self.guests.shares.len();
        while !self.guests.shares.is_empty() {
            self.end_share(self.guests.shares.len() - 1, why);
        }
        n
    }

    pub fn guest_shares(&self) -> Vec<GuestShare> {
        self.guests
            .shares
            .iter()
            .map(|s| GuestShare {
                window: s.window,
                rate_hz: s.rate_hz,
                since: s.since,
                until: s.until,
                size: s.size,
                frames: s.feed.frames(),
                bytes: s.feed.bytes(),
                guests: s.guests.iter().map(|g| g.key.clone()).collect(),
            })
            .collect()
    }

    pub fn guest_counts(&self) -> GuestCounts {
        self.guests.counts
    }

    pub fn guest_input(
        &mut self,
        window: WindowId,
        guest: &str,
        ev: GuestEvent,
    ) -> Result<(), GuestRefusal> {
        let r = self.guest_event(window, guest, ev);
        let c = &mut self.guests.counts;
        match r {
            Ok(()) => c.applied += 1,
            Err(GuestRefusal::NotShared) => c.not_shared += 1,
            Err(GuestRefusal::NotGranted) => c.not_granted += 1,
            Err(GuestRefusal::NotFocused) => c.not_focused += 1,
            Err(GuestRefusal::HostActive) => c.host_active += 1,
            Err(GuestRefusal::Invalid) => c.invalid += 1,
        }
        r
    }

    fn guest_event(
        &mut self,
        window: WindowId,
        guest: &str,
        ev: GuestEvent,
    ) -> Result<(), GuestRefusal> {
        let now = now_ns();
        let Some(k) = self.guests.shares.iter().position(|s| s.window == window) else {
            return Err(GuestRefusal::NotShared);
        };
        let Some(g) = self.guests.shares[k]
            .guests
            .iter()
            .position(|g| &*g.key == guest)
        else {
            return Err(GuestRefusal::NotGranted);
        };
        if !ev.valid() {
            return Err(GuestRefusal::Invalid);
        }
        if self.seat.router.focus() != Target::Program(window) {
            return Err(GuestRefusal::NotFocused);
        }
        if self
            .guests
            .host_input_at
            .is_some_and(|t| now.saturating_sub(t) < HOST_WINS)
        {
            return Err(GuestRefusal::HostActive);
        }
        let Some((_, rect)) = self.guest_root(window) else {
            return Err(GuestRefusal::NotShared);
        };
        let local = |at: [f32; 2]| [rect[0] + at[0] * rect[2], rect[1] + at[1] * rect[3]];
        let ev = match ev {
            GuestEvent::Motion { at } => ProgramEv::Motion { local: local(at) },
            GuestEvent::Axis { at, steps } => ProgramEv::Axis {
                frame: AxisFrame::wheel(steps),
                local: local(at),
            },
            GuestEvent::Button {
                at,
                button,
                pressed,
            } => {
                let held = &mut self.guests.shares[k].guests[g].buttons;
                hold(held, button, pressed, MAX_HELD_BUTTONS)?;
                ProgramEv::Button {
                    button,
                    pressed,
                    local: local(at),
                }
            }
            GuestEvent::Key {
                keysym,
                mods,
                pressed,
            } => {
                let (code, masks) = self
                    .seat
                    .keyboard
                    .guest_key(keysym, mods)
                    .ok_or(GuestRefusal::Invalid)?;
                let held = &mut self.guests.shares[k].guests[g].keys;
                hold(held, code, pressed, MAX_HELD_KEYS)?;
                ProgramEv::Key {
                    keysym,
                    code,
                    pressed,
                    mods,
                    text: None,
                    masks,
                }
            }
        };
        self.input_seq += 1;
        self.seat.program.push(ProgramInput {
            seq: self.input_seq,
            window,
            ev,
            time: now,
        });
        Ok(())
    }

    pub(crate) fn on_guest_ctl(&mut self, op: super::proto::GuestCtl) {
        use super::proto::GuestCtl;
        match op {
            GuestCtl::Media {
                window,
                grant,
                reply,
            } => {
                let r = match grant {
                    Some((feed, rate_hz, lifetime)) => {
                        self.grant_guest_media(window, feed, rate_hz, lifetime)
                    }
                    None => {
                        self.revoke_guest_media(window);
                        Ok(0)
                    }
                };
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            GuestCtl::Input {
                window,
                guest,
                granted,
                reply,
            } => {
                let r = if granted {
                    self.grant_guest_input(window, &guest)
                } else {
                    self.revoke_guest_input(window, &guest);
                    Ok(())
                };
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            GuestCtl::Event {
                window,
                guest,
                ev,
                reply,
            } => {
                let r = self.guest_input(window, &guest, ev);
                if let Some(tx) = reply {
                    let _ = tx.send(r);
                }
            }
            GuestCtl::Withdraw { why } => {
                self.withdraw_guest_grants(why);
            }
            GuestCtl::Probe { reply } => {
                let _ = reply.send((self.guest_shares(), self.guest_counts()));
            }
        }
    }

    pub(crate) fn guest_host_input(&mut self, now: Ns) {
        if !self.guests.shares.is_empty() {
            self.guests.host_input_at = Some(now);
        }
    }

    pub(crate) fn guest_window_gone(&mut self, window: WindowId) {
        if let Some(k) = self.guests.shares.iter().position(|s| s.window == window) {
            self.end_share(k, Withdrawal::WindowGone);
        }
    }

    fn end_share(&mut self, k: usize, why: Withdrawal) {
        let share = self.guests.shares.remove(k);
        share.feed.end();
        for g in &share.guests {
            self.release_guest(share.window, g);
        }
        if let Some((frame, _)) = share.frame {
            self.cancel_capture(frame);
        }
        self.end_capture_session(share.session);
        self.guests.counts.withdrawn += 1;
        self.guests.counts.last_withdrawal = Some(why);
    }

    fn release_guest(&mut self, window: WindowId, g: &Guest) {
        let now = now_ns();
        let masks = self.seat.keyboard.masks();
        let mods = self.seat.mods;
        for &code in &g.keys {
            self.input_seq += 1;
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Key {
                    keysym: 0,
                    code,
                    pressed: false,
                    mods,
                    text: None,
                    masks,
                },
                time: now,
            });
        }
        for &button in &g.buttons {
            self.input_seq += 1;
            self.seat.program.push(ProgramInput {
                seq: self.input_seq,
                window,
                ev: ProgramEv::Button {
                    button,
                    pressed: false,
                    local: [0.0, 0.0],
                },
                time: now,
            });
        }
    }

    pub(crate) fn guests_deadline(&self) -> Option<Ns> {
        self.guests
            .shares
            .iter()
            .map(|s| {
                let next = match s.frame {
                    Some((_, true)) => s.asked_at.saturating_add(REFRESH),
                    Some((_, false)) => s.until,
                    None => s.asked_at.saturating_add(NS_PER_SEC / u64::from(s.rate_hz)),
                };
                next.min(s.until)
            })
            .min()
    }

    pub(crate) fn guests_tick(&mut self, now: Ns) {
        if self.guests.shares.is_empty() {
            return;
        }
        let mut k = 0;
        while k < self.guests.shares.len() {
            let s = &self.guests.shares[k];
            if self.guest_root(s.window).is_none() {
                self.end_share(k, Withdrawal::WindowGone);
            } else if now >= s.until {
                self.end_share(k, Withdrawal::Expired);
            } else {
                k += 1;
            }
        }
        for k in 0..self.guests.shares.len() {
            if let Some((frame, true)) = self.guests.shares[k].frame
                && now >= self.guests.shares[k].asked_at.saturating_add(REFRESH)
            {
                self.cancel_capture(frame);
                self.guests.shares[k].frame = None;
            }
            let s = &self.guests.shares[k];
            if s.frame.is_some()
                || now < s.asked_at.saturating_add(NS_PER_SEC / u64::from(s.rate_hz))
            {
                continue;
            }
            let Some((root, rect)) = self.guest_root(s.window) else {
                continue;
            };
            let Some(size) = picture_size(rect) else {
                continue;
            };
            if size != s.size {
                let old = s.session;
                self.end_capture_session(old);
                self.guests.next_session += 1;
                let s = &mut self.guests.shares[k];
                s.session = GUEST_SESSION | self.guests.next_session;
                s.size = size;
                s.shown_at = None;
                s.feed.resize(size);
            }
            self.guests.next_frame += 1;
            let frame = GUEST_FRAME | self.guests.next_frame;
            let s = &mut self.guests.shares[k];
            let waits = s.shown_at.is_some_and(|t| now < t.saturating_add(REFRESH));
            s.frame = Some((frame, waits));
            s.asked_at = now;
            let (session, write) = (s.session, s.feed.writer());
            self.capture(
                frame,
                session,
                CaptureTarget::Window { root },
                CaptureDst::Shm {
                    width: size[0],
                    height: size[1],
                    stride: size[0] * 4,
                    fourcc: crate::surfaces::drm_format::XBGR8888,
                    write,
                },
                &[],
                false,
                !waits,
            );
        }
    }

    pub(crate) fn guest_capture_admitted(&self, session: u64, window: WindowId) -> bool {
        session & GUEST_SESSION != 0
            && self
                .guests
                .shares
                .iter()
                .any(|s| s.session == session && s.window == window)
    }

    pub(crate) fn guest_capture_events(&mut self) {
        let frame_of = |e: &CaptureEvent| match e {
            CaptureEvent::Done { frame, .. } | CaptureEvent::Failed { frame, .. } => *frame,
        };
        if !self
            .surfaces
            .captures
            .events
            .iter()
            .any(|e| frame_of(e) & GUEST_FRAME != 0)
        {
            return;
        }
        let now = now_ns();
        let events = std::mem::take(&mut self.surfaces.captures.events);
        let mut rest = Vec::with_capacity(events.len());
        for e in events {
            let frame = frame_of(&e);
            if frame & GUEST_FRAME == 0 {
                rest.push(e);
                continue;
            }
            let Some(s) = self
                .guests
                .shares
                .iter_mut()
                .find(|s| s.frame.is_some_and(|(f, _)| f == frame))
            else {
                continue;
            };
            s.frame = None;
            match e {
                CaptureEvent::Done { .. } => {
                    s.shown_at = Some(now);
                    s.feed.published();
                    self.guests.counts.frames += 1;
                }
                CaptureEvent::Failed {
                    reason: CaptureFailure::BufferConstraints,
                    ..
                } => s.size = [0, 0],
                CaptureEvent::Failed { .. } => {}
            }
        }
        self.surfaces.captures.events = rest;
    }
}

fn hold(held: &mut Vec<u32>, code: u32, pressed: bool, max: usize) -> Result<(), GuestRefusal> {
    match (pressed, held.iter().position(|&c| c == code)) {
        (true, Some(_)) => Ok(()),
        (true, None) if held.len() < max => {
            held.push(code);
            Ok(())
        }
        (true, None) => Err(GuestRefusal::Invalid),
        (false, Some(i)) => {
            held.swap_remove(i);
            Ok(())
        }
        (false, None) => Err(GuestRefusal::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_the_windows_size_scaled_down_to_the_largest() {
        assert_eq!(picture_size([0.0, 0.0, 640.0, 480.0]), Some([640, 480]));
        assert_eq!(
            picture_size([-10.0, -5.0, 2560.0, 1440.0]),
            Some([1280, 720])
        );
        assert_eq!(picture_size([0.0, 0.0, 800.0, 4000.0]), Some([216, 1080]));
        assert_eq!(picture_size([0.0, 0.0, 0.0, 100.0]), None);
    }

    #[test]
    fn events_out_of_bounds_are_invalid() {
        let ok = GuestEvent::Button {
            at: [0.5, 1.0],
            button: button::LEFT,
            pressed: true,
        };
        assert!(ok.valid());
        for bad in [
            GuestEvent::Motion { at: [1.5, 0.0] },
            GuestEvent::Motion {
                at: [f32::NAN, 0.0],
            },
            GuestEvent::Button {
                at: [0.0, 0.0],
                button: 1,
                pressed: true,
            },
            GuestEvent::Axis {
                at: [0.0, 0.0],
                steps: [0.0, 11.0],
            },
            GuestEvent::Axis {
                at: [0.0, 0.0],
                steps: [0.0, 0.0],
            },
            GuestEvent::Key {
                keysym: 0,
                mods: Mods(0),
                pressed: true,
            },
            GuestEvent::Key {
                keysym: 0x61,
                mods: Mods(Mods::CAPS_LOCK),
                pressed: true,
            },
        ] {
            assert!(!bad.valid(), "{bad:?}");
        }
    }

    #[test]
    fn a_release_takes_only_what_is_held() {
        let mut held = Vec::new();
        assert_eq!(hold(&mut held, 30, false, 2), Err(GuestRefusal::Invalid));
        assert_eq!(hold(&mut held, 30, true, 2), Ok(()));
        assert_eq!(hold(&mut held, 30, true, 2), Ok(()), "a repeat");
        assert_eq!(hold(&mut held, 31, true, 2), Ok(()));
        assert_eq!(hold(&mut held, 32, true, 2), Err(GuestRefusal::Invalid));
        assert_eq!(hold(&mut held, 30, false, 2), Ok(()));
        assert_eq!(held, vec![31]);
    }

    #[test]
    fn a_feed_publishes_only_while_live() {
        let feed = GuestFeed::new();
        feed.start();
        feed.resize([2, 1]);
        let write = feed.writer();
        assert!(write([0, 0, 2, 1], &[1, 2, 3, 0, 4, 5, 6, 0], 8));
        assert!(!write([1, 0, 2, 1], &[0; 8], 8), "past the picture");
        assert_eq!(feed.take(), None, "nothing completed yet");
        feed.published();
        assert_eq!(
            feed.take(),
            Some(GuestPicture {
                width: 2,
                height: 1,
                rgba: vec![1, 2, 3, 255, 4, 5, 6, 255],
            })
        );
        assert_eq!(feed.take(), None, "taken once");
        feed.published();
        feed.end();
        assert!(!feed.live());
        assert_eq!(feed.take(), None, "nothing after the grant ends");
        assert!(!write([0, 0, 2, 1], &[0; 8], 8));
        assert_eq!(feed.frames(), 2);
    }
}
