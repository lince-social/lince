//! Guest grants between the call and the Park (stage 026; R0284, H9).
//!
//! The Stage holds the grants (`lince_stage::stage::guests`): a Park window's guest media grant
//! and each guest's input grant on it. Three threads meet here, each doing only its own part:
//!
//! - **the Stage thread** (the glue, `programs/guests.rs`, and Edit → Park → External capture):
//!   grants and revokes on the Stage, then says here which window is shared, through which feed
//!   and to whom input is granted; it takes guests' events from here and hands them to the Stage,
//!   which applies or refuses each one;
//! - **the call's media task** (`adapter/media/calls.rs`): says who is in the call, publishes the
//!   shared window's pictures as the call's screen source and puts the guests' input signals
//!   here; when the call ends it asks the Stage thread to withdraw every grant;
//! - **the interface** reads the call's participants here, to offer an input grant per person.
//!
//! Nothing here grants anything: a stale or forged entry can only be refused by the Stage.

use lince_stage::stage::guests::{GuestEvent, GuestFeed};
use std::collections::VecDeque;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// Guests' events waiting for the Stage thread; more are dropped (and counted).
const MAX_WAITING: usize = 256;
/// The picture rate asked for a shared window and how long its grant lives.
pub const SHARE_RATE_HZ: u32 = 10;
pub const SHARE_SECONDS: u64 = 3600;

/// A call participant other than this device: its key (`organ:person:device`) and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub key: Arc<str>,
    pub name: Arc<str>,
}

/// The shared Park window, as the Stage thread last granted it.
#[derive(Clone, Debug)]
pub struct Shared {
    pub window: u32,
    pub title: Arc<str>,
    pub feed: GuestFeed,
    pub rate_hz: u32,
    /// When the grant ends, Unix seconds.
    pub expires_at: u64,
    /// The guests holding input on it (participant keys).
    pub controllers: Vec<Arc<str>>,
}

#[derive(Default)]
struct Hub {
    /// The call's other participants while this device is in a call.
    people: Option<Vec<Person>>,
    shared: Option<Shared>,
    waiting: VecDeque<(Arc<str>, GuestEvent)>,
    dropped: u64,
    /// The call ended: every grant is to be withdrawn.
    ended: bool,
    /// The call asked the shared window's media grant to end ("Stop sharing screen").
    stop: bool,
    waker: Option<UnixStream>,
}

fn hub() -> MutexGuard<'static, Hub> {
    static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
    HUB.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn wake(h: &mut Hub) {
    if let Some(w) = h.waker.as_mut() {
        let _ = w.write_all(&[1]);
    }
}

/// The glue's wake-up: written when the Stage thread has guests' work to do.
pub(crate) fn set_waker(waker: UnixStream) {
    hub().waker = Some(waker);
}

/// The call task: this device is in a call with `people` (updated at every poll).
pub(crate) fn in_call(people: Vec<Person>) {
    hub().people = Some(people);
}

/// The call task: this device left the call (or the call ended): the Stage thread withdraws
/// every guest grant.
pub(crate) fn call_ended() {
    let mut h = hub();
    h.people = None;
    h.waiting.clear();
    h.ended = true;
    wake(&mut h);
}

/// The call's other participants, while this device is in a call.
pub(crate) fn people() -> Option<Vec<Person>> {
    hub().people.clone()
}

/// The shared window, while one is.
pub(crate) fn shared() -> Option<Shared> {
    hub().shared.clone()
}

/// The Stage thread: the shared window now.
pub(crate) fn set_shared(shared: Option<Shared>) {
    let mut h = hub();
    if shared.is_none() {
        h.waiting.clear();
    }
    h.shared = shared;
}

/// The call task: guest `guest`'s events for the shared window. `false` when they were dropped
/// (no window shared, or too many waiting).
pub(crate) fn push_input(guest: Arc<str>, events: impl IntoIterator<Item = GuestEvent>) -> bool {
    let mut h = hub();
    if h.shared.is_none() {
        h.dropped += 1;
        return false;
    }
    let mut all = true;
    for ev in events {
        if h.waiting.len() >= MAX_WAITING {
            h.dropped += 1;
            all = false;
            continue;
        }
        h.waiting.push_back((guest.clone(), ev));
    }
    wake(&mut h);
    all
}

/// The call task: the call's "Stop sharing screen" ends the shared window's media grant.
pub(crate) fn stop_sharing() {
    let mut h = hub();
    if h.shared.is_some() {
        h.stop = true;
        wake(&mut h);
    }
}

/// What the Stage thread has to do now: the guests' events, whether every grant ends (the call
/// ended) and whether the media grant ends (the call stopped sharing).
pub(crate) struct Work {
    pub events: Vec<(Arc<str>, GuestEvent)>,
    pub ended: bool,
    pub stop: bool,
}

pub(crate) fn take_work() -> Work {
    let mut h = hub();
    Work {
        events: h.waiting.drain(..).collect(),
        ended: std::mem::take(&mut h.ended),
        stop: std::mem::take(&mut h.stop),
    }
}

/// Events dropped before the Stage saw them.
pub(crate) fn dropped() -> u64 {
    hub().dropped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_waits_only_while_a_window_is_shared_and_a_call_end_clears_it() {
        call_ended();
        set_shared(None);
        let _ = take_work();
        let ev = GuestEvent::Motion { at: [0.5, 0.5] };
        assert!(!push_input("g".into(), [ev]), "nothing is shared");
        set_shared(Some(Shared {
            window: 3,
            title: "Editor".into(),
            feed: GuestFeed::new(),
            rate_hz: SHARE_RATE_HZ,
            expires_at: 0,
            controllers: Vec::new(),
        }));
        in_call(vec![Person {
            key: "g".into(),
            name: "Guest".into(),
        }]);
        assert!(push_input("g".into(), [ev, ev]));
        assert!(!push_input("g".into(), vec![ev; MAX_WAITING]), "bounded");
        let work = take_work();
        assert_eq!(work.events.len(), MAX_WAITING);
        assert!(!work.ended && !work.stop);
        stop_sharing();
        assert!(take_work().stop);
        call_ended();
        let work = take_work();
        assert!(work.ended && work.events.is_empty());
        assert_eq!(people(), None);
        set_shared(None);
    }
}
