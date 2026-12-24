use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use smithay::reexports::wayland_server::backend::ClientId as WlClientId;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use crate::event::Event;
use crate::state::{State, caps_of};
use crate::types::{Automation, AutomationRequest, AutomationStatus};

#[allow(
    missing_docs,
    non_upper_case_globals,
    non_snake_case,
    unused_imports,
    clippy::all,
    reason = "generated from the protocol's XML"
)]
pub(crate) mod protocol {
    use smithay::reexports::wayland_server;

    use self::__interfaces::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        wayland_scanner::generate_interfaces!("protocols/lince-park-control-v1.xml");
    }

    wayland_scanner::generate_server_code!("protocols/lince-park-control-v1.xml");
}

use protocol::lince_park_control_v1::{LinceParkControlV1 as Manager, Request};

pub const ARGUMENT_LIMIT: usize = 16 * 1024;
pub const IN_FLIGHT_LIMIT: usize = 16;
pub const EVENT_LIMIT: usize = 256;
pub const REQUESTS_PER_SECOND: u32 = 64;
pub const REQUEST_BURST: u32 = 32;
pub const RESPONSE_LIMIT: usize = 48 * 1024;
pub const CHANGE_RESYNC: u32 = 32;
const MAX_BINDINGS: usize = 64;
const MAX_IN_FLIGHT: usize = 128;
const DEADLINE: Duration = Duration::from_secs(10);

const RESPONSE_SEALS: SealFlags = SealFlags::SEAL
    .union(SealFlags::SHRINK)
    .union(SealFlags::GROW)
    .union(SealFlags::WRITE);

fn response_file(bytes: &[u8]) -> std::io::Result<std::fs::File> {
    if bytes.len() > RESPONSE_LIMIT {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the response exceeds its size bound",
        ));
    }
    let mut file = std::fs::File::from(memfd_create(
        c"lince-control-response",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?);
    file.write_all(bytes)?;
    fcntl_add_seals(&file, RESPONSE_SEALS)?;
    Ok(file)
}

pub fn failed_json(code: &str, message: &str) -> String {
    let mut out = String::with_capacity(64 + message.len());
    out.push_str("{\"kind\":\"failed\",\"failure\":{\"code\":\"");
    out.push_str(code);
    out.push_str("\",\"message\":\"");
    for c in message.chars().take(4096) {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push_str("\"}}");
    out
}

fn integer(value: &str) -> Option<u64> {
    (!value.is_empty() && value.len() <= 20 && value.bytes().all(|b| b.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

struct Rate {
    credits: u128,
    last: Instant,
}

impl Rate {
    fn new(now: Instant) -> Rate {
        Rate {
            credits: u128::from(REQUEST_BURST) * 1_000_000_000,
            last: now,
        }
    }

    fn take(&mut self, now: Instant) -> bool {
        let added = now
            .saturating_duration_since(self.last)
            .as_nanos()
            .saturating_mul(u128::from(REQUESTS_PER_SECOND));
        self.credits = self
            .credits
            .saturating_add(added)
            .min(u128::from(REQUEST_BURST) * 1_000_000_000);
        self.last = now;
        if self.credits < 1_000_000_000 {
            return false;
        }
        self.credits -= 1_000_000_000;
        true
    }
}

#[derive(Default)]
struct Flow {
    serial: u64,
    acknowledged: u64,
    pending: VecDeque<(u64, String)>,
}

impl Flow {
    fn room(&self, reserved: usize) -> bool {
        self.pending.len().saturating_add(reserved) < EVENT_LIMIT
    }

    fn issue(&mut self, reserved: usize) -> Result<(u64, String), &'static str> {
        if !self.room(reserved) {
            return Err("Acknowledge delivered management events before sending more requests");
        }
        let mut bytes = [0u8; 16];
        match rustix::rand::getrandom(&mut bytes[..], rustix::rand::GetRandomFlags::NONBLOCK) {
            Ok(n) if n == bytes.len() => {}
            _ => return Err("The management flow token could not be initialized"),
        }
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or("Management event identifiers are exhausted")?;
        self.pending.push_back((self.serial, token.clone()));
        Ok((self.serial, token))
    }

    fn acknowledge(&mut self, serial: u64, token: &str) -> bool {
        if serial <= self.acknowledged {
            return true;
        }
        if token.len() != 32
            || !self
                .pending
                .iter()
                .any(|(sent, expected)| *sent == serial && expected == token)
        {
            return false;
        }
        self.acknowledged = serial;
        while self
            .pending
            .front()
            .is_some_and(|(sent, _)| *sent <= serial)
        {
            self.pending.pop_front();
        }
        true
    }
}

struct Binding {
    manager: Manager,
    grants: Automation,
    alive: bool,
    pending: BTreeMap<u32, (AutomationRequest, Instant)>,
    rate: Rate,
    flow: Flow,
    subscribed: bool,
    dirty: u32,
    changes: usize,
    last_change: Option<u64>,
}

impl Binding {
    fn fatal(&mut self, reason: &str) {
        self.alive = false;
        self.manager.post_error(0u32, reason);
    }

    fn reply(&mut self, id: u32, json: &str) {
        let file = match response_file(json.as_bytes()) {
            Ok(f) => f,
            Err(_) => return self.fatal("The bounded management response could not be stored"),
        };
        match self.flow.issue(self.pending.len()) {
            Ok((serial, token)) => self
                .manager
                .reply(id, file.as_fd(), serial.to_string(), token),
            Err(reason) => self.fatal(reason),
        }
    }

    fn failed(&mut self, id: u32, code: &str, message: &str) {
        self.reply(id, &failed_json(code, message));
    }

    fn admission(&mut self, id: u32, now: Instant) -> bool {
        if id == 0 {
            self.failed(
                id,
                "invalid-arguments",
                "Request identifiers must be nonzero.",
            );
            return false;
        }
        if self.pending.contains_key(&id) {
            self.fatal("A request identifier is already in flight");
            return false;
        }
        if !self.rate.take(now) {
            self.failed(
                id,
                "rate-limited",
                "Management requests exceeded the connection rate limit.",
            );
            return false;
        }
        if !self.flow.room(self.pending.len()) {
            self.fatal("Acknowledge delivered management events before sending more requests");
            return false;
        }
        true
    }

    fn changed(&mut self, revision: u64) {
        if !self.subscribed
            || self.dirty == 0
            || !self.flow.room(self.pending.len())
            || self.last_change.is_some_and(|s| s > self.flow.acknowledged)
        {
            return;
        }
        let scope = if self.changes > EVENT_LIMIT {
            CHANGE_RESYNC
        } else {
            self.dirty
        };
        match self.flow.issue(self.pending.len()) {
            Ok((serial, token)) => {
                self.manager
                    .changed(revision.to_string(), scope, serial.to_string(), token);
                self.last_change = Some(serial);
                self.dirty = 0;
                self.changes = 0;
            }
            Err(reason) => self.fatal(reason),
        }
    }
}

pub(crate) struct Control {
    bindings: Vec<Binding>,
    next_ticket: u64,
    revision: u64,
    reported: AutomationStatus,
}

impl Control {
    pub(crate) fn new(dh: &DisplayHandle) -> Control {
        dh.create_global::<State, Manager, _>(1, ());
        Control {
            bindings: Vec::new(),
            next_ticket: 0,
            revision: 1,
            reported: AutomationStatus::default(),
        }
    }

    fn status(&self) -> AutomationStatus {
        let mut s = AutomationStatus::default();
        for b in self
            .bindings
            .iter()
            .filter(|b| b.alive && b.manager.is_alive())
        {
            s.readers += u16::from(b.grants.contains(Automation::WINDOW_LIST));
            s.controllers += u16::from(b.grants.contains(Automation::DESKTOP_CONTROL));
            s.pending = s.pending.saturating_add(b.pending.len() as u16);
        }
        s
    }
}

fn permitted(client: &Client) -> bool {
    let a = caps_of(client).automation;
    a.contains(Automation::WINDOW_LIST) || a.contains(Automation::DESKTOP_CONTROL)
}

impl GlobalDispatch<Manager, ()> for State {
    fn bind(
        state: &mut Self,
        _dh: &DisplayHandle,
        client: &Client,
        resource: New<Manager>,
        _data: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let manager = init.init(resource, ());
        if !permitted(client) {
            manager.post_error(0u32, "The management connection is not authorized");
            return;
        }
        let owned = state.control.bindings.iter().any(|b| {
            b.alive
                && b.manager.is_alive()
                && b.manager.client().is_some_and(|c| c.id() == client.id())
        });
        if owned || state.control.bindings.len() >= MAX_BINDINGS {
            manager.post_error(
                0u32,
                "Only one management binding per authorized connection is supported",
            );
            return;
        }
        let grants = caps_of(client).automation;
        state.control.bindings.push(Binding {
            manager,
            grants,
            alive: true,
            pending: BTreeMap::new(),
            rate: Rate::new(Instant::now()),
            flow: Flow::default(),
            subscribed: false,
            dirty: 0,
            changes: 0,
            last_change: None,
        });
        state.automation_refresh();
    }

    fn can_view(client: Client, _data: &()) -> bool {
        permitted(&client)
    }
}

impl Dispatch<Manager, ()> for State {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &Manager,
        request: Request,
        _data: &(),
        _dh: &DisplayHandle,
        _init: &mut DataInit<'_, Self>,
    ) {
        let Some(index) = state
            .control
            .bindings
            .iter()
            .position(|b| &b.manager == resource && b.alive)
        else {
            return;
        };
        let now = Instant::now();
        let locked = state.is_locked();
        let input_owned = state.automation_input_owned();
        let total: usize = state.control.bindings.iter().map(|b| b.pending.len()).sum();
        let binding = &mut state.control.bindings[index];
        match request {
            Request::Destroy => binding.alive = false,
            Request::Acknowledge { serial, token } => {
                if !integer(&serial).is_some_and(|s| binding.flow.acknowledge(s, &token)) {
                    binding
                        .fatal("The acknowledgement does not match a delivered management event");
                }
            }
            Request::Subscribe { enabled } => {
                if !binding.rate.take(now) {
                    binding.failed(
                        0,
                        "rate-limited",
                        "Management requests exceeded the connection rate limit.",
                    );
                } else if enabled > 1 || !binding.grants.contains(Automation::WINDOW_LIST) {
                    binding.failed(
                        0,
                        "denied",
                        "Observing desktop state requires WindowList permission.",
                    );
                } else {
                    binding.subscribed = enabled == 1;
                    (binding.dirty, binding.changes) = if binding.subscribed {
                        (CHANGE_RESYNC, 1)
                    } else {
                        (0, 0)
                    };
                }
            }
            Request::Snapshot {
                id,
                revision,
                cursor,
            } => {
                if !binding.admission(id, now) {
                } else if !binding.grants.contains(Automation::WINDOW_LIST) {
                    binding.failed(
                        id,
                        "denied",
                        "Reading desktop state requires WindowList permission.",
                    );
                } else if let Some(revision) = integer(&revision) {
                    state.control.next_ticket += 1;
                    let request = AutomationRequest(state.control.next_ticket);
                    state.control.bindings[index]
                        .pending
                        .insert(id, (request, now));
                    state.emit(Event::AutomationSnapshot {
                        request,
                        revision,
                        cursor,
                    });
                } else {
                    binding.failed(id, "invalid-arguments", "Use a decimal snapshot revision.");
                }
            }
            Request::Invoke { id, body } => {
                if !binding.admission(id, now) {
                } else if !binding.grants.contains(Automation::DESKTOP_CONTROL) {
                    binding.failed(
                        id,
                        "denied",
                        "Invoking desktop commands requires DesktopControl permission.",
                    );
                } else if locked {
                    binding.failed(
                        id,
                        "locked",
                        "Desktop commands are unavailable while the session is locked.",
                    );
                } else if input_owned {
                    binding.failed(id, "unavailable", "Finish the current application popup or input-method interaction before using desktop automation.");
                } else if body.len() > ARGUMENT_LIMIT {
                    binding.failed(
                        id,
                        "invalid-arguments",
                        "The management invocation exceeds 16 KiB.",
                    );
                } else if binding.pending.len() >= IN_FLIGHT_LIMIT || total >= MAX_IN_FLIGHT {
                    binding.failed(
                        id,
                        "busy",
                        "The bounded management queue is busy. Retry after a terminal reply.",
                    );
                } else {
                    let grants = binding.grants;
                    state.control.next_ticket += 1;
                    let request = AutomationRequest(state.control.next_ticket);
                    state.control.bindings[index]
                        .pending
                        .insert(id, (request, now));
                    state.emit(Event::AutomationInvoke {
                        request,
                        grants,
                        body,
                    });
                }
            }
        }
        state.automation_refresh();
    }

    fn destroyed(state: &mut Self, _client: WlClientId, resource: &Manager, _data: &()) {
        if let Some(b) = state
            .control
            .bindings
            .iter_mut()
            .find(|b| &b.manager == resource)
        {
            b.alive = false;
        }
        state.automation_refresh();
    }
}

impl State {
    fn automation_input_owned(&self) -> bool {
        use smithay::wayland::input_method::InputMethodSeat;
        self.popup_grab.is_some() || self.seat.input_method().keyboard_grabbed()
    }

    pub(crate) fn automation_refresh(&mut self) {
        if !self.control.bindings.is_empty() {
            let now = Instant::now();
            let revision = self.control.revision;
            for b in &mut self.control.bindings {
                if !b.alive || !b.manager.is_alive() {
                    continue;
                }
                let late: Vec<u32> = b
                    .pending
                    .iter()
                    .filter(|(_, (_, at))| now.saturating_duration_since(*at) >= DEADLINE)
                    .map(|(id, _)| *id)
                    .collect();
                for id in late {
                    b.pending.remove(&id);
                    b.failed(id, "cancelled", "The command deadline elapsed. Refresh state before retrying; do not assume that no change occurred.");
                }
                b.changed(revision);
            }
            self.control
                .bindings
                .retain(|b| b.alive && b.manager.is_alive());
        }
        let status = self.control.status();
        if status != self.control.reported {
            self.control.reported = status;
            self.emit(Event::AutomationStatusChanged { status });
        }
    }

    pub(crate) fn automation_reply(&mut self, request: AutomationRequest, json: &str) {
        for b in &mut self.control.bindings {
            let Some(id) = b
                .pending
                .iter()
                .find(|(_, (r, _))| *r == request)
                .map(|(id, _)| *id)
            else {
                continue;
            };
            b.pending.remove(&id);
            if !b.alive || !b.manager.is_alive() {
                break;
            }
            if json.len() > RESPONSE_LIMIT {
                b.failed(
                    id,
                    "unavailable",
                    "This reply exceeds the bounded response size.",
                );
            } else {
                b.reply(id, json);
            }
            break;
        }
        self.automation_refresh();
    }

    pub(crate) fn automation_changed(&mut self, revision: u64, scope: u32) {
        self.control.revision = revision;
        for b in &mut self.control.bindings {
            if b.subscribed {
                b.dirty |= scope;
                b.changes = b.changes.saturating_add(1);
            }
        }
        self.automation_refresh();
    }

    pub(crate) fn automation_revoke(&mut self) {
        for b in &mut self.control.bindings {
            b.fatal("The session owner revoked desktop automation access");
        }
        self.automation_refresh();
    }

    pub(crate) fn automation_status(&self) -> AutomationStatus {
        self.control.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_bucket_limits_bursts_and_refills_from_elapsed_time() {
        let start = Instant::now();
        let mut rate = Rate::new(start);
        for _ in 0..REQUEST_BURST {
            assert!(rate.take(start));
        }
        assert!(!rate.take(start));
        assert!(
            rate.take(start + Duration::from_millis(1000 / u64::from(REQUESTS_PER_SECOND) + 1))
        );
        assert!(
            !rate.take(start + Duration::from_millis(1000 / u64::from(REQUESTS_PER_SECOND) + 1))
        );
    }

    #[test]
    fn flow_keeps_room_for_reserved_replies_and_refuses_a_guessed_acknowledgement() {
        let mut flow = Flow::default();
        let (serial, token) = flow.issue(0).unwrap();
        assert!(!flow.acknowledge(serial, "00000000000000000000000000000000"));
        assert!(!flow.acknowledge(serial + 1, &token));
        assert!(flow.acknowledge(serial, &token));
        assert!(flow.acknowledge(serial, "anything"));
        assert!(
            flow.pending.is_empty(),
            "the acknowledged event is no longer pending"
        );
        for _ in 0..EVENT_LIMIT - IN_FLIGHT_LIMIT {
            flow.issue(IN_FLIGHT_LIMIT).unwrap();
        }
        assert!(!flow.room(IN_FLIGHT_LIMIT));
        assert!(flow.issue(IN_FLIGHT_LIMIT).is_err());
        for reserved in (0..IN_FLIGHT_LIMIT).rev() {
            flow.issue(reserved).unwrap();
        }
        assert_eq!(flow.pending.len(), EVENT_LIMIT);
        assert!(flow.issue(0).is_err());
        assert!(!Flow::default().room(EVENT_LIMIT));
    }

    #[test]
    fn a_failure_is_the_contracts_json_with_its_text_escaped() {
        assert_eq!(
            failed_json("denied", "a \"b\" \\ c\n"),
            r#"{"kind":"failed","failure":{"code":"denied","message":"a \"b\" \\ c\n"}}"#
        );
    }

    #[test]
    fn a_reply_is_a_sealed_file_within_the_size_bound() {
        use std::os::unix::fs::FileExt;
        let file = response_file(&vec![b'x'; RESPONSE_LIMIT]).unwrap();
        assert!(file.write_all_at(b"y", 0).is_err());
        assert!(file.set_len(1).is_err());
        assert!(response_file(&vec![0; RESPONSE_LIMIT + 1]).is_err());
    }

    #[test]
    fn protocol_integers_are_plain_decimals() {
        assert_eq!(integer("18446744073709551615"), Some(u64::MAX));
        assert_eq!(integer("18446744073709551616"), None);
        assert_eq!(integer(""), None);
        assert_eq!(integer("+1"), None);
        assert_eq!(integer(" 1"), None);
    }
}
