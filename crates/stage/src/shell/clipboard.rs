//! Copy and paste between native content and programs, and between native elements (design:
//! `02e` §10.2, `01` §6 "clipboard and primary selection shared between programs and native
//! editors"; DECISIONS.md DS-90).
//!
//! Two selections, the clipboard and the primary selection (what is selected now; a middle click
//! pastes it), each owned by native content, by a program, or by nobody. The Stage keeps who owns
//! each and what types it offers; it never holds the data.
//!
//! ```text
//! copy in a field      Content  SetSelection { id, mimes }            → owner: native
//!                      Stage    ProgramEv::Selection                  → the glue: set_selection
//! a program pastes     glue     Stage::selection_requested(mime, fd)
//!                      Stage    UiEvent::SelectionRequest { id, mime } → Content
//!                      Content  SelectionData { id, mime, data }      → a worker writes the pipe
//! a program copies     glue     Stage::programs_selection(mimes)      → owner: programs
//! paste in a field     Content  Paste { item, seq, mimes }
//!                      Stage    ProgramEv::SelectionRead { ticket, mime, limit } → the glue: a
//!                               pipe, request_selection, a worker reads it
//!                      glue     Stage::selection_read(ticket, data)
//!                      Stage    UiEvent::Paste { seq, item, mime, data } → Content
//! field to field       the same Paste, answered from Content's own SelectionData: no pipe
//! ```
//!
//! - **Nothing blocks the Stage thread.** A program's pipe is read and written on a worker
//!   ([`read_within`], [`write_within`]): never more than the paste's limit, never idle for longer
//!   than [`PIPE_IDLE`], never longer than [`PIPE_TOTAL`] in all.
//! - **Every paste is answered once**: with the type chosen and the data, or with an empty type
//!   and no data when the selection is empty or offers none of the types asked, the owner does
//!   not answer in time, or the data passes the limit.
//! - **Types** are compared without case; a paste that names none asks for text
//!   ([`TEXT_MIMES`]). The answer names the type as the paste asked for it.
//! - **Without a glue** (no Compositor) native elements still copy to each other. The glue says
//!   it is there with [`Stage::share_selections`]; only then are native selections announced to
//!   programs. In a window the parent seat independently shares the clipboard with the desktop.
//!   Reads carry the same tickets and use the same limits as reads from programs.

use crate::host::{ClipboardEvent, Host};
use crate::stage::Stage;
use crate::stage::input::ProgramEv;
use crate::time::{Ns, now_ns};
use lince_wire::{InputSeq, ItemId, UiEvent};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most a paste reads, bytes: more is a failure, never a cut.
pub const PASTE_LIMIT: usize = 64 << 20;

/// How long a program may leave a selection's pipe without reading or writing a byte.
pub const PIPE_IDLE: Duration = Duration::from_secs(5);

/// How long a whole read or write of a selection's pipe may take.
pub const PIPE_TOTAL: Duration = Duration::from_secs(60);

/// How long Content has to hand over a native selection's data.
const NATIVE_WAIT_NS: Ns = 2_000_000_000;

/// How long the Stage waits for the glue's answer to a read: past any read the glue allows.
const READ_WAIT_NS: Ns = 70_000_000_000;

/// The text types, best first: what a paste that names no type asks for.
pub const TEXT_MIMES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];

/// Who holds a selection.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
enum Owner {
    #[default]
    Nobody,
    /// Native content: Content's id for it and the types it offers.
    Native { id: u32, mimes: Vec<Box<str>> },
    /// The desktop around the nested window. Read only on a native paste.
    Desktop { mimes: Vec<Box<str>> },
    /// A program: the types it offers.
    Programs { mimes: Vec<Box<str>> },
}

/// Who waits for Content to hand over a native selection's data.
#[derive(Debug)]
enum Waiter {
    /// A program that pasted: the pipe it reads.
    Program(OwnedFd),
    /// A native element that pasted, and the type as it asked for it.
    Paste {
        item: ItemId,
        seq: InputSeq,
        asked: Box<str>,
    },
}

#[derive(Debug)]
struct Waiting {
    id: u32,
    mime: Box<str>,
    who: Waiter,
    until: Ns,
}

/// A paste waiting for the glue to read a program's selection.
#[derive(Debug)]
struct Reading {
    ticket: u64,
    item: ItemId,
    seq: InputSeq,
    /// The type as the paste asked for it.
    asked: Box<str>,
    until: Ns,
}

/// The selections and what waits on them.
#[derive(Debug, Default)]
pub(crate) struct Clipboard {
    /// The clipboard, then the primary selection.
    owners: [Owner; 2],
    /// In the order asked: Content answers each request once, in that order.
    waiting: Vec<Waiting>,
    reading: Vec<Reading>,
    next_ticket: u64,
    /// A glue announces native selections to programs.
    shared: bool,
    /// Pastes answered, those answered with nothing, and native selections written to programs.
    counts: [u64; 3],
}

/// The type to ask a selection for: the first of `wanted` (text when empty) among `offered`,
/// without case — as the paste named it and as the owner offers it.
fn pick(wanted: &[Box<str>], offered: &[Box<str>]) -> Option<(Box<str>, Box<str>)> {
    let find = |w: &str| {
        offered
            .iter()
            .find(|o| o.eq_ignore_ascii_case(w))
            .map(|o| (Box::from(w), o.clone()))
    };
    if wanted.is_empty() {
        TEXT_MIMES.iter().find_map(|w| find(w))
    } else {
        wanted.iter().find_map(|w| find(w))
    }
}

/// Only answer a request for a type we advertised, including the plain-text
/// aliases offered by the nested seat for UTF-8.
fn desktop_mime(offered: &[Box<str>], requested: &str) -> Option<Box<str>> {
    offered
        .iter()
        .find(|mime| mime.eq_ignore_ascii_case(requested))
        .or_else(|| {
            if !TEXT_MIMES[1..=2]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(requested))
            {
                return None;
            }
            offered
                .iter()
                .find(|mime| mime.eq_ignore_ascii_case(TEXT_MIMES[0]))
        })
        .cloned()
}

/// Reads `fd` to its end, on a worker's thread: at most `limit` bytes — a byte more is a failure
/// —, giving up when no byte comes for `idle` or the whole read passes `total`. `None` for any
/// failure. Never call it on the Stage thread.
pub fn read_within(fd: OwnedFd, limit: usize, idle: Duration, total: Duration) -> Option<Vec<u8>> {
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    fcntl_setfl(&fd, fcntl_getfl(&fd).ok()? | OFlags::NONBLOCK).ok()?;
    let end = Instant::now() + total;
    let mut out: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 64 << 10];
    loop {
        match rustix::io::read(&fd, &mut buf) {
            Ok(0) => return Some(out),
            Ok(n) => {
                if out.len() + n > limit {
                    return None;
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(rustix::io::Errno::INTR) => {}
            Err(rustix::io::Errno::AGAIN) => {
                let left = end.checked_duration_since(Instant::now())?.min(idle);
                let wait = rustix::time::Timespec {
                    tv_sec: left.as_secs() as i64,
                    tv_nsec: i64::from(left.subsec_nanos()),
                };
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                match poll(&mut fds, Some(&wait)) {
                    Ok(0) => return None,
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(_) => return None,
                }
            }
            Err(_) => return None,
        }
    }
}

/// Writes `data` into `fd` and closes it, on a worker's thread: giving up when the reader takes
/// no byte for `idle` or the whole write passes `total`. Whether all of it was written. Never
/// call it on the Stage thread.
pub fn write_within(fd: OwnedFd, data: &[u8], idle: Duration, total: Duration) -> bool {
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    let Ok(flags) = fcntl_getfl(&fd) else {
        return false;
    };
    if fcntl_setfl(&fd, flags | OFlags::NONBLOCK).is_err() {
        return false;
    }
    let end = Instant::now() + total;
    let mut at = 0;
    while at < data.len() {
        match rustix::io::write(&fd, &data[at..]) {
            Ok(n) => at += n,
            Err(rustix::io::Errno::INTR) => {}
            Err(rustix::io::Errno::AGAIN) => {
                let Some(left) = end.checked_duration_since(Instant::now()) else {
                    return false;
                };
                let left = left.min(idle);
                let wait = rustix::time::Timespec {
                    tv_sec: left.as_secs() as i64,
                    tv_nsec: i64::from(left.subsec_nanos()),
                };
                let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
                match poll(&mut fds, Some(&wait)) {
                    Ok(0) => return false,
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(_) => return false,
                }
            }
            Err(_) => return false,
        }
    }
    true
}

impl<H: Host> Stage<H> {
    /// A paste's answer: the type as it was asked for and the data, or — nothing to paste — an
    /// empty type and no data.
    fn answer_paste(&mut self, item: ItemId, seq: InputSeq, found: Option<(Box<str>, Arc<[u8]>)>) {
        let counts = &mut self.shell.clipboard.counts;
        counts[0] += 1;
        counts[1] += u64::from(found.is_none());
        let (mime, data) = found.unwrap_or_else(|| ("".into(), Arc::from(&[][..])));
        self.send_ui(UiEvent::Paste {
            seq,
            item,
            mime,
            data,
        });
    }

    /// Pastes answered so far, those answered with nothing among them, and native selections
    /// handed to programs.
    pub fn clipboard_counts(&self) -> [u64; 3] {
        self.shell.clipboard.counts
    }

    /// The glue is there (the Compositor's front end): from now on native selections are
    /// announced to programs (`ProgramEv::Selection`), the ones held now at once.
    pub fn share_selections(&mut self) {
        if self.shell.clipboard.shared {
            return;
        }
        self.shell.clipboard.shared = true;
        for k in 0..2 {
            if let Owner::Native { mimes, .. } = &self.shell.clipboard.owners[k] {
                let mimes: Arc<[Box<str>]> = mimes.clone().into();
                self.tell_glue(ProgramEv::Selection {
                    primary: k == 1,
                    mimes: Some(mimes),
                });
            }
        }
    }

    /// Service the parent seat without exposing its clipboard to programs inside
    /// Lince. The clipboard is shared on explicit copy, never on text selection.
    pub(crate) fn desktop_clipboard_event(&mut self, event: ClipboardEvent) {
        let owner = &mut self.shell.clipboard.owners[0];
        match event {
            ClipboardEvent::Selection(mimes) => {
                if !matches!(owner, Owner::Programs { .. }) {
                    *owner = if mimes.is_empty() {
                        Owner::Nobody
                    } else {
                        Owner::Desktop { mimes }
                    };
                }
            }
            ClipboardEvent::Cancelled(id) => {
                if matches!(owner, Owner::Native { id: current, .. } if *current == id) {
                    *owner = Owner::Nobody;
                    if self.shell.clipboard.shared {
                        self.tell_glue(ProgramEv::Selection {
                            primary: false,
                            mimes: None,
                        });
                    }
                }
            }
            ClipboardEvent::Send { id, mime, fd } => {
                // A late request for a previous copy must never receive a newer secret.
                if let Owner::Native { id: current, mimes } = owner
                    && *current == id
                    && let Some(offered) = desktop_mime(mimes, &mime)
                {
                    self.selection_requested(false, &offered, fd);
                }
            }
            ClipboardEvent::Read { ticket, data } => self.selection_read(ticket, data),
        }
    }

    /// `ShellRequest::SetSelection` and `SetPrimary`: native content holds the clipboard
    /// (`primary`: the primary selection) as Content's `id`, offering `mimes`; with no types it
    /// lets go of it. Programs hear of it through the glue.
    pub fn set_native_selection(&mut self, primary: bool, id: u32, mimes: Vec<Box<str>>) {
        let k = usize::from(primary);
        let c = &mut self.shell.clipboard;
        if mimes.is_empty() {
            if !matches!(c.owners[k], Owner::Native { .. }) {
                return;
            }
            c.owners[k] = Owner::Nobody;
            if !primary {
                self.host.offer_clipboard(id, &[]);
            }
            if c.shared {
                self.tell_glue(ProgramEv::Selection {
                    primary,
                    mimes: None,
                });
            }
            return;
        }
        if !primary {
            self.host.offer_clipboard(id, &mimes);
        }
        let offered: Arc<[Box<str>]> = mimes.clone().into();
        c.owners[k] = Owner::Native { id, mimes };
        if c.shared {
            self.tell_glue(ProgramEv::Selection {
                primary,
                mimes: Some(offered),
            });
        }
    }

    /// The glue's `SelectionChanged`: a program holds the clipboard (`primary`: the primary
    /// selection) offering `mimes`, or the program that held it let go (`None`).
    pub fn programs_selection(&mut self, primary: bool, mimes: Option<Vec<Box<str>>>) {
        let owner = &mut self.shell.clipboard.owners[usize::from(primary)];
        match mimes {
            Some(mimes) => *owner = Owner::Programs { mimes },
            None if matches!(owner, Owner::Programs { .. }) => *owner = Owner::Nobody,
            None => {}
        }
    }

    /// `ShellRequest::Paste` and `PastePrimary`: element `item` asks for the clipboard (`primary`:
    /// the primary selection) as the first of `mimes` its owner offers (text when empty), for
    /// input `seq`. Answered once with `UiEvent::Paste`: from Content's own data when native
    /// content holds the selection, else by a worker reading from the parent seat or a program.
    pub fn paste(&mut self, primary: bool, item: ItemId, seq: InputSeq, mimes: &[Box<str>]) {
        let now = now_ns();
        match self.shell.clipboard.owners[usize::from(primary)].clone() {
            Owner::Nobody => self.answer_paste(item, seq, None),
            Owner::Native { id, mimes: offered } => match pick(mimes, &offered) {
                Some((asked, mime)) => {
                    self.shell.clipboard.waiting.push(Waiting {
                        id,
                        mime: mime.clone(),
                        who: Waiter::Paste { item, seq, asked },
                        until: now + NATIVE_WAIT_NS,
                    });
                    self.send_ui(UiEvent::SelectionRequest { id, mime });
                }
                None => self.answer_paste(item, seq, None),
            },
            Owner::Programs { mimes: offered } | Owner::Desktop { mimes: offered } => {
                let Some((asked, mime)) = pick(mimes, &offered) else {
                    return self.answer_paste(item, seq, None);
                };
                let c = &mut self.shell.clipboard;
                c.next_ticket += 1;
                let ticket = c.next_ticket;
                c.reading.push(Reading {
                    ticket,
                    item,
                    seq,
                    asked,
                    until: now + READ_WAIT_NS,
                });
                if matches!(c.owners[usize::from(primary)], Owner::Desktop { .. }) {
                    if !self.host.read_clipboard(ticket, &mime) {
                        self.selection_read(ticket, None);
                    }
                } else {
                    self.tell_glue(ProgramEv::SelectionRead {
                        ticket,
                        primary,
                        mime,
                        limit: PASTE_LIMIT,
                    });
                }
            }
        }
    }

    /// The glue's `SelectionRequested`: a program asks for the clipboard (`primary`: the primary
    /// selection) native content holds, as `mime`, into pipe `fd`. Content is asked for the data;
    /// a worker writes it. With no native owner the pipe closes empty.
    pub fn selection_requested(&mut self, primary: bool, mime: &str, fd: OwnedFd) {
        let Owner::Native { id, .. } = self.shell.clipboard.owners[usize::from(primary)] else {
            return;
        };
        self.shell.clipboard.waiting.push(Waiting {
            id,
            mime: mime.into(),
            who: Waiter::Program(fd),
            until: now_ns() + NATIVE_WAIT_NS,
        });
        self.send_ui(UiEvent::SelectionRequest {
            id,
            mime: mime.into(),
        });
    }

    /// `ShellRequest::SelectionData`: Content's data of native selection `id` as `mime`, for the
    /// request that has waited longest for it — a worker writes a program's pipe, a native
    /// element's paste is answered with the same data.
    pub fn selection_data(&mut self, id: u32, mime: &str, data: Arc<[u8]>) {
        let Some(k) = self
            .shell
            .clipboard
            .waiting
            .iter()
            .position(|w| w.id == id && &*w.mime == mime)
        else {
            self.counters.requests_ignored += 1;
            return;
        };
        match self.shell.clipboard.waiting.remove(k).who {
            Waiter::Program(fd) => {
                self.shell.clipboard.counts[2] += 1;
                let _ = std::thread::Builder::new()
                    .name("selection-write".into())
                    .spawn(move || write_within(fd, &data, PIPE_IDLE, PIPE_TOTAL));
            }
            Waiter::Paste { item, seq, asked } => self.answer_paste(item, seq, Some((asked, data))),
        }
    }

    /// The glue's answer to `ProgramEv::SelectionRead` `ticket`: what its worker read from the
    /// program's pipe, or `None` (the program offers nothing, the read failed, passed the limit or
    /// ran out of time).
    pub fn selection_read(&mut self, ticket: u64, data: Option<Arc<[u8]>>) {
        let Some(k) = self
            .shell
            .clipboard
            .reading
            .iter()
            .position(|r| r.ticket == ticket)
        else {
            return;
        };
        let r = self.shell.clipboard.reading.remove(k);
        self.answer_paste(r.item, r.seq, data.map(|d| (r.asked, d)));
    }

    /// When the oldest wait on a selection ends.
    pub(crate) fn clipboard_deadline(&self) -> Option<Ns> {
        let c = &self.shell.clipboard;
        c.waiting
            .iter()
            .map(|w| w.until)
            .chain(c.reading.iter().map(|r| r.until))
            .min()
    }

    /// Waits that ran out of time end: a program's pipe closes empty, a paste is answered with
    /// nothing. One comparison while nothing waits.
    pub(crate) fn clipboard_tick(&mut self, now: Ns) {
        let c = &mut self.shell.clipboard;
        if c.waiting.is_empty() && c.reading.is_empty() {
            return;
        }
        let mut unanswered: Vec<(ItemId, InputSeq)> = Vec::new();
        let mut k = 0;
        while k < c.waiting.len() {
            if c.waiting[k].until > now {
                k += 1;
                continue;
            }
            if let Waiter::Paste { item, seq, .. } = c.waiting.remove(k).who {
                unanswered.push((item, seq));
            }
        }
        let mut k = 0;
        while k < c.reading.len() {
            if c.reading[k].until > now {
                k += 1;
                continue;
            }
            let r = c.reading.remove(k);
            unanswered.push((r.item, r.seq));
        }
        for (item, seq) in unanswered {
            self.answer_paste(item, seq, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn boxed(types: &[&str]) -> Vec<Box<str>> {
        types.iter().map(|t| Box::from(*t)).collect()
    }

    #[test]
    fn a_paste_takes_the_first_type_asked_that_is_offered_without_case() {
        let offered = boxed(&["TEXT/PLAIN", "image/png", "UTF8_STRING"]);
        assert_eq!(
            pick(&boxed(&["image/jpeg", "image/png", "text/plain"]), &offered),
            Some(("image/png".into(), "image/png".into()))
        );
        assert_eq!(
            pick(&boxed(&["text/plain"]), &offered),
            Some(("text/plain".into(), "TEXT/PLAIN".into()))
        );
        assert_eq!(
            pick(&[], &offered),
            Some(("text/plain".into(), "TEXT/PLAIN".into()))
        );
        assert_eq!(
            pick(&[], &boxed(&["STRING", "UTF8_STRING"])),
            Some(("UTF8_STRING".into(), "UTF8_STRING".into()))
        );
        assert_eq!(pick(&boxed(&["image/png"]), &boxed(&["text/plain"])), None);
        assert_eq!(pick(&[], &[]), None);
    }

    #[test]
    fn a_pipe_is_read_to_its_end_within_the_limit() {
        let (reader, mut writer) = std::io::pipe().expect("a pipe");
        let w = std::thread::spawn(move || {
            for _ in 0..4 {
                writer.write_all(&[7u8; 100_000]).expect("write");
            }
        });
        let got = read_within(
            OwnedFd::from(reader),
            1 << 20,
            Duration::from_secs(5),
            Duration::from_secs(30),
        );
        w.join().expect("writer");
        assert_eq!(got.as_ref().map(Vec::len), Some(400_000));
        assert!(got.is_some_and(|d| d.iter().all(|&b| b == 7)));
    }

    #[test]
    fn a_read_past_the_limit_or_left_idle_fails() {
        let (reader, mut writer) = std::io::pipe().expect("a pipe");
        let w = std::thread::spawn(move || {
            let _ = writer.write_all(&[1u8; 2_001]);
        });
        assert_eq!(
            read_within(
                OwnedFd::from(reader),
                2_000,
                Duration::from_secs(5),
                Duration::from_secs(30)
            ),
            None
        );
        w.join().expect("writer");
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let t = Instant::now();
        assert_eq!(
            read_within(
                OwnedFd::from(reader),
                2_000,
                Duration::from_millis(60),
                Duration::from_secs(30)
            ),
            None
        );
        assert!(
            t.elapsed() >= Duration::from_millis(60) && t.elapsed() < Duration::from_secs(10),
            "{:?}",
            t.elapsed()
        );
        let (reader2, mut writer2) = std::io::pipe().expect("a pipe");
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let w = std::thread::spawn(move || {
            while !stopped.load(std::sync::atomic::Ordering::Relaxed)
                && writer2.write_all(&[2u8]).is_ok()
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let t = Instant::now();
        assert_eq!(
            read_within(
                OwnedFd::from(reader2),
                1 << 20,
                Duration::from_secs(5),
                Duration::from_millis(120)
            ),
            None
        );
        assert!(
            t.elapsed() >= Duration::from_millis(120) && t.elapsed() < Duration::from_secs(10),
            "{:?}",
            t.elapsed()
        );
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        w.join().expect("writer");
        drop(writer);
    }

    #[test]
    fn a_write_reaches_a_reader_and_gives_up_on_one_that_never_reads() {
        let data = vec![9u8; 300_000];
        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        let sent = data.clone();
        let w = std::thread::spawn(move || {
            write_within(
                OwnedFd::from(writer),
                &sent,
                Duration::from_secs(5),
                Duration::from_secs(30),
            )
        });
        let mut got = Vec::new();
        reader.read_to_end(&mut got).expect("read");
        assert!(w.join().expect("writer"));
        assert_eq!(got, data);
        let (reader, writer) = std::io::pipe().expect("a pipe");
        let t = Instant::now();
        assert!(!write_within(
            OwnedFd::from(writer),
            &data,
            Duration::from_millis(60),
            Duration::from_secs(30)
        ));
        assert!(
            t.elapsed() >= Duration::from_millis(60) && t.elapsed() < Duration::from_secs(10),
            "{:?}",
            t.elapsed()
        );
        drop(reader);
        let (reader, writer) = std::io::pipe().expect("a pipe");
        drop(reader);
        assert!(!write_within(
            OwnedFd::from(writer),
            &data,
            Duration::from_secs(5),
            Duration::from_secs(30)
        ));
    }
}
