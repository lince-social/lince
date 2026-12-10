//! Remote call guests' grants on program windows (stage 026; R0284, `Durable-model-contracts` H9).
//!
//! Sharing a room or a window's place with others grants nothing here. Two grants, each for one
//! program window and nothing else (never an output, the desktop, a file, a microphone or a
//! camera), are given and taken back separately:
//!
//! - **Media** ([`Stage::grant_guest_media`]): the window's pictures are published to a
//!   [`GuestFeed`] at an admitted rate (at most [`MAX_RATE_HZ`]) for an admitted lifetime (at most
//!   [`MAX_LIFETIME`]). They come from the Stage's own capture of the window alone (`capture.rs`,
//!   a session of the Stage's own, [`GUEST_SESSION`]), not from an operating system's screen
//!   capture, and they do not depend on the local capture grant (`CAPTURE_OK`, Edit → Park →
//!   External capture), which stays the grant of capture clients on this machine. A picture is
//!   asked for when the window changes, and again every [`REFRESH`] so a new viewer gets one.
//! - **Input** ([`Stage::grant_guest_input`]), for one guest of the call (its participant key) on
//!   a window whose media is granted: the guest's pointer and keys ([`GuestEvent`]) reach that
//!   window through the same queue the Stage's own input reaches programs by (`ProgramInput`).
//!
//! **Focus ownership.** The host keeps the seat. A guest's event is applied only while the window
//! holds the host's keyboard focus and the host has not used a pointer, key or touch for
//! [`HOST_WINS`]; it never moves the focus, raises or moves a window, and never reaches the
//! canvas, an element or another window. Everything else is refused and counted
//! ([`GuestCounts`]), never applied.
//!
//! **Withdrawal.** Revoking media ends the window's input grants with it; the feed stops at once
//! ([`GuestFeed::live`] goes false before the call returns), queued pictures are dropped and keys
//! or buttons a guest held are released. [`Stage::withdraw_guest_grants`] ends every grant: the
//! glue calls it when the session locks or the call ends. Nothing is granted again by itself.

use super::Stage;
use super::input::{AxisFrame, ProgramEv, ProgramInput};
use crate::host::Host;
use crate::input::route::Target;
use crate::surfaces::{CaptureDst, CaptureEvent, CaptureFailure, CaptureTarget, ShmWrite};
use crate::time::{NS_PER_SEC, Ns, now_ns};
use lince_wire::{Keysym, Mods, WindowId, button};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The bit that marks the Stage's own capture sessions for guests; the Compositor's sessions are
/// small counters and never carry it.
pub const GUEST_SESSION: u64 = 1 << 62;
/// The bit that marks the Stage's own capture frames for guests (kept from the glue's events).
pub const GUEST_FRAME: u64 = 1 << 62;
/// The highest picture rate a media grant admits.
pub const MAX_RATE_HZ: u32 = 10;
/// The longest a media grant lives before it ends by itself.
pub const MAX_LIFETIME: Ns = 2 * 3600 * NS_PER_SEC;
/// The shortest media grant.
pub const MIN_LIFETIME: Ns = NS_PER_SEC;
/// How long after the host's own pointer, key or touch a guest's event is refused.
pub const HOST_WINS: Ns = 500_000_000;
/// A window that does not change is captured again this often.
pub const REFRESH: Ns = 2 * NS_PER_SEC;
/// Guests that may hold input on one window.
pub const MAX_GUESTS: usize = 5;
/// The longest guest key (a call participant's `organ:person:device`).
pub const MAX_GUEST_KEY: usize = 512;
/// The largest picture published: wider or taller windows are scaled down.
pub const MAX_PICTURE: [u32; 2] = [1280, 1080];
/// Keys and buttons one guest may hold down at once.
const MAX_HELD_KEYS: usize = 16;
const MAX_HELD_BUTTONS: usize = 8;
/// The highest pointer button a guest may press (`BTN_TASK`).
const LAST_BUTTON: u32 = 0x117;
/// The highest keysym (`xkb` keysyms are 29 bits).
const LAST_KEYSYM: Keysym = 0x1fff_ffff;

/// Where a window's published pictures go: the Stage writes them, the call's media worker takes
/// the newest one. Cheap to clone; every clone is the same feed.
#[derive(Clone, Default)]
pub struct GuestFeed(Arc<Feed>);

#[derive(Default)]
struct Feed {
    live: Arc<AtomicBool>,
    picture: Mutex<Picture>,
    frames: AtomicU64,
    bytes: AtomicU64,
}

/// The newest picture, `R G B X` bytes, and how many were completed and taken.
#[derive(Default)]
struct Picture {
    size: [u32; 2],
    rgbx: Vec<u8>,
    done: u64,
    taken: u64,
}

/// One published picture: RGBA, opaque.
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

    /// Whether the window's media grant holds: false from the moment it is revoked, withdrawn
    /// or expired, before any later picture could be taken.
    pub fn live(&self) -> bool {
        self.0.live.load(Ordering::Acquire)
    }

    /// Whether `other` is this same feed (a clone of it).
    pub fn same(&self, other: &GuestFeed) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The flag [`GuestFeed::live`] reads, for a worker that checks it on its own thread.
    pub fn live_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0.live)
    }

    /// Pictures published so far, and their bytes.
    pub fn frames(&self) -> u64 {
        self.0.frames.load(Ordering::Relaxed)
    }

    pub fn bytes(&self) -> u64 {
        self.0.bytes.load(Ordering::Relaxed)
    }

    /// The newest picture, once, while the grant holds; `None` when there is no newer one.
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

    /// A picture of `size` from now on (a new capture session: its first frame is whole).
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

    /// What the capture worker writes a picture's rectangles with (`ShmWrite`): into the feed's
    /// picture, while the grant holds.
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

/// A guest's pointer or key on a shared window. Points are fractions of the published picture
/// (0 to 1 across and down), so a guest needs no size of the host's; keys are keysyms with the
/// guest's Shift, Ctrl, Alt and logo modifiers, resolved by the host's keymap.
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
    /// Wheel steps, across and down.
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
    /// Whether the event is within its bounds: points inside the picture, a pointer button,
    /// at most ten wheel steps, a keysym with only Shift, Ctrl, Alt and logo.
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

/// Why a guest's event was not applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestRefusal {
    /// The window's media is not granted (never, revoked, withdrawn, expired, unmapped).
    NotShared,
    /// This guest holds no input grant on the window.
    NotGranted,
    /// The window does not hold the host's keyboard focus.
    NotFocused,
    /// The host used its own pointer, keys or touch within [`HOST_WINS`].
    HostActive,
    /// Out of bounds, a key the keymap cannot type, or a release of what the guest does not hold.
    Invalid,
}

/// Why a grant was not given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestError {
    /// No mapped program window has this id.
    NoWindow,
    /// Input asked for a window whose media is not granted.
    NotShared,
    /// [`MAX_GUESTS`] guests hold input on the window already.
    TooManyGuests,
    /// The guest's key is empty, too long or has control characters.
    InvalidGuest,
}

/// Why grants ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Withdrawal {
    Revoked,
    SessionLocked,
    CallEnded,
    WindowGone,
    Expired,
}

/// What became of guests' events and pictures, for the resource view and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuestCounts {
    pub applied: u64,
    pub not_shared: u64,
    pub not_granted: u64,
    pub not_focused: u64,
    pub host_active: u64,
    pub invalid: u64,
    /// Pictures published.
    pub frames: u64,
    /// Media grants that ended (each takes the window's input grants with it), and why the
    /// newest ended.
    pub withdrawn: u64,
    pub last_withdrawal: Option<Withdrawal>,
}

impl GuestCounts {
    /// Every refused event.
    pub fn refused(&self) -> u64 {
        self.not_shared + self.not_granted + self.not_focused + self.host_active + self.invalid
    }
}

/// A window's media grant as the Stage holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct GuestShare {
    pub window: WindowId,
    pub rate_hz: u32,
    pub since: Ns,
    pub until: Ns,
    /// The published picture's size, px (zero before the first).
    pub size: [u32; 2],
    pub frames: u64,
    pub bytes: u64,
    /// The guests that hold input on it.
    pub guests: Vec<Arc<str>>,
}

/// The Stage's guest grants.
#[derive(Default)]
pub(crate) struct Guests {
    shares: Vec<Share>,
    counts: GuestCounts,
    /// The host's newest pointer, key or touch event.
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
    /// The frame asked for and not answered yet, and whether it waits for a change.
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

/// The picture size for a window's root rectangle `[x, y, w, h]`: its logical size, scaled down
/// to [`MAX_PICTURE`]. `None` for an empty window.
fn picture_size(rect: [f32; 4]) -> Option<[u32; 2]> {
    let (w, h) = (rect[2], rect[3]);
    if !(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite()) {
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
    /// The root surface of mapped program window `window` and its rectangle in the window's box
    /// (logical px), what is captured and what guests' points are fractions of.
    fn guest_root(&self, window: WindowId) -> Option<(u64, [f32; 4])> {
        let win = self
            .surfaces
            .windows
            .get(window as usize)
            .filter(|w| w.mapped)?;
        let t = win.tree.first()?;
        Some((t.surface, [t.offset[0], t.offset[1], t.size[0], t.size[1]]))
    }

    /// Grants window `window`'s pictures to the call's guests through `feed`, at most `rate_hz`
    /// per second for `lifetime`: answers the admitted rate. A window shared already is shared
    /// afresh (its input grants end with the old grant).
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

    /// Takes window `window`'s media grant back, and its input grants with it. `false` if it had
    /// none.
    pub fn revoke_guest_media(&mut self, window: WindowId) -> bool {
        match self.guests.shares.iter().position(|s| s.window == window) {
            Some(k) => {
                self.end_share(k, Withdrawal::Revoked);
                true
            }
            None => false,
        }
    }

    /// Lets guest `guest` (a call participant's key) operate window `window`, whose media must be
    /// granted.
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

    /// Takes guest `guest`'s input grant on window `window` back: what it held down is released.
    /// `false` if it had none.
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

    /// Ends every guest grant (the session locked, the call ended): answers how many windows were
    /// shared. Nothing is granted again until the host grants it.
    pub fn withdraw_guest_grants(&mut self, why: Withdrawal) -> usize {
        let n = self.guests.shares.len();
        while !self.guests.shares.is_empty() {
            self.end_share(self.guests.shares.len() - 1, why);
        }
        n
    }

    /// The windows shared with guests now.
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

    /// Guest `guest`'s event for window `window`: applied to that window only, as the Stage's own
    /// input is, while the grants hold and the host's focus and input allow it (see the module).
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

    /// The control ring's `StageCtl::Guest`.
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

    /// The host used its own pointer, keys or touch: guests wait [`HOST_WINS`].
    pub(crate) fn guest_host_input(&mut self, now: Ns) {
        if !self.guests.shares.is_empty() {
            self.guests.host_input_at = Some(now);
        }
    }

    /// Window `window` unmapped: its grants end.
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

    /// Releases what guest `g` held down on window `window`.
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

    /// When the guests' grants next need the Stage: a picture to ask for, a waiting one to ask
    /// again at once, a lifetime that ends.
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

    /// Each turn: grants whose window went or whose lifetime ended end; each shared window gets
    /// its next picture asked for, at its rate.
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

    /// Whether capture session `session` of window `window` is a guest grant's: the capture of a
    /// window without the local capture grant is admitted for it.
    pub(crate) fn guest_capture_admitted(&self, session: u64, window: WindowId) -> bool {
        session & GUEST_SESSION != 0
            && self
                .guests
                .shares
                .iter()
                .any(|s| s.session == session && s.window == window)
    }

    /// Takes the answers to guests' frames out of the turn's capture events (the glue never
    /// sees them): a done frame publishes its picture.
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

/// Keeps what a guest holds down: a press adds (at most `max`), a release takes away what it
/// holds and is refused otherwise.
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
