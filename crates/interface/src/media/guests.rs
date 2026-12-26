use lince_stage::stage::guests::{GuestEvent, GuestFeed};
use std::collections::VecDeque;
#[cfg(target_os = "linux")]
use std::io::Write;
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

const MAX_WAITING: usize = 256;
pub const SHARE_RATE_HZ: u32 = 10;
pub const SHARE_SECONDS: u64 = 3600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub key: Arc<str>,
    pub name: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct Shared {
    pub window: u32,
    pub title: Arc<str>,
    pub feed: GuestFeed,
    pub rate_hz: u32,
    pub expires_at: u64,
    pub controllers: Vec<Arc<str>>,
}

#[derive(Default)]
struct Hub {
    people: Option<Vec<Person>>,
    shared: Option<Shared>,
    waiting: VecDeque<(Arc<str>, GuestEvent)>,
    dropped: u64,
    ended: bool,
    stop: bool,
    #[cfg(target_os = "linux")]
    waker: Option<UnixStream>,
}

fn hub() -> MutexGuard<'static, Hub> {
    static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
    HUB.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

#[cfg(not(target_os = "linux"))]
fn wake(_: &mut Hub) {}

#[cfg(target_os = "linux")]
fn wake(h: &mut Hub) {
    if let Some(w) = h.waker.as_mut() {
        let _ = w.write_all(&[1]);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn set_waker(waker: UnixStream) {
    hub().waker = Some(waker);
}

pub(crate) fn in_call(people: Vec<Person>) {
    hub().people = Some(people);
}

pub(crate) fn call_ended() {
    let mut h = hub();
    h.people = None;
    h.waiting.clear();
    h.ended = true;
    wake(&mut h);
}

pub(crate) fn people() -> Option<Vec<Person>> {
    hub().people.clone()
}

pub(crate) fn shared() -> Option<Shared> {
    hub().shared.clone()
}

pub(crate) fn set_shared(shared: Option<Shared>) {
    let mut h = hub();
    if shared.is_none() {
        h.waiting.clear();
    }
    h.shared = shared;
}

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

pub(crate) fn stop_sharing() {
    let mut h = hub();
    if h.shared.is_some() {
        h.stop = true;
        wake(&mut h);
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct Work {
    pub events: Vec<(Arc<str>, GuestEvent)>,
    pub ended: bool,
    pub stop: bool,
}

#[cfg(target_os = "linux")]
pub(crate) fn take_work() -> Work {
    let mut h = hub();
    Work {
        events: h.waiting.drain(..).collect(),
        ended: std::mem::take(&mut h.ended),
        stop: std::mem::take(&mut h.stop),
    }
}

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
