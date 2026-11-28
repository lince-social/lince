//! Copy and paste on a Stage with no GPU and no Compositor (DS-90): a copy in one native element
//! pasted into another with no pipe; what the glue is told and asked, with a stand-in glue (the
//! test's extension records the Stage's events and calls its API as the Program's glue does); a
//! program's paste of native data written to its pipe by a worker; pastes that find nothing or
//! whose owner does not answer; the primary selection apart from the clipboard. The test plays
//! Content (transactions, the ordered ring).

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::clipboard::PASTE_LIMIT;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{ProgramEv, ProgramInput, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::{ContentEnds, ItemId, ShellRequest, Txn, UiEvent};
use std::collections::VecDeque;
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const TEXT: &str = "text/plain;charset=utf-8";

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

/// A stand-in glue: runs the test's calls on the Stage thread and keeps what the Stage tells the
/// glue.
struct Glue {
    fd: OwnedFd,
    calls: Arc<Mutex<VecDeque<Call>>>,
    told: Arc<Mutex<Vec<ProgramEv>>>,
}

impl StageExtension<NullHost> for Glue {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.fd.as_fd()]
    }
    fn dispatch(&mut self, stage: &mut Stage<NullHost>, _now: lince_stage::time::Ns) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buf);
        while let Some(f) = self.calls.lock().expect("calls").pop_front() {
            f(stage);
        }
    }
    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, _events: &[SurfaceEvent]) {}
    fn program_input(&mut self, _stage: &mut Stage<NullHost>, input: &[ProgramInput]) {
        self.told.lock().expect("told").extend(input.iter().map(|i| i.ev.clone()));
    }
}

struct Rig {
    stage: StageHandle,
    content: ContentEnds,
    calls: Arc<Mutex<VecDeque<Call>>>,
    told: Arc<Mutex<Vec<ProgramEv>>>,
    kick: OwnedFd,
    turn: u64,
    items: [ItemId; 2],
}

impl Rig {
    fn call<R: Send + 'static>(&mut self, f: impl FnOnce(&mut Stage<NullHost>) -> R + Send + 'static) -> R {
        let (tx, rx) = mpsc::channel();
        self.calls.lock().expect("calls").push_back(Box::new(move |s| {
            let _ = tx.send(f(s));
        }));
        rustix::io::write(&self.kick, &1u64.to_ne_bytes()).expect("kick");
        rx.recv_timeout(PATIENCE).expect("the Stage ran the call")
    }

    fn request(&mut self, req: ShellRequest) {
        self.turn += 1;
        self.content.txn_tx.send(Box::new(Txn { turn: self.turn, shell: vec![req], ..Default::default() }));
        self.content.txn_tx.flush();
    }

    /// The next event of the ordered ring that `pick` takes.
    fn event<T>(&mut self, what: &str, pick: impl Fn(&UiEvent) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = self.content.ui_rx.recv() {
                if let Some(t) = pick(&e) {
                    return t;
                }
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn paste_answer(&mut self, what: &str) -> (u64, ItemId, String, Vec<u8>) {
        self.event(what, |e| match e {
            UiEvent::Paste { seq, item, mime, data } => Some((*seq, *item, mime.to_string(), data.to_vec())),
            _ => None,
        })
    }

    fn selection_request(&mut self, what: &str) -> (u32, String) {
        self.event(what, |e| match e {
            UiEvent::SelectionRequest { id, mime } => Some((*id, mime.to_string())),
            _ => None,
        })
    }

    /// What the Stage told the glue since the last look, once `ok` holds for it.
    fn told(&mut self, what: &str, ok: impl Fn(&[ProgramEv]) -> bool) -> Vec<ProgramEv> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            {
                let mut t = self.told.lock().expect("told");
                if ok(&t) {
                    return std::mem::take(&mut *t);
                }
            }
            assert!(Instant::now() < deadline, "{what}: {:?}", self.told.lock().expect("told"));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn barrier(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    }
}

fn mimes(types: &[&str]) -> Vec<Box<str>> {
    types.iter().map(|t| Box::from(*t)).collect()
}

fn start() -> Rig {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let fd = rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK).expect("eventfd");
    let kick = fd.try_clone().expect("dup");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let told: Arc<Mutex<Vec<ProgramEv>>> = Arc::default();
    let glue = Glue { fd, calls: calls.clone(), told: told.clone() };
    let (stage, _grants, items) = spawn_null_with(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let mut item = |x: f64| s.add_item(ws, Pose::flat(x, 0.0), [60.0, 40.0, 0.0], 0xFF20_2020, Authority::Authored).expect("item");
        ([item(-100.0), item(100.0)], glue)
    })
    .expect("stage");
    let mut r = Rig { stage, content, calls, told, kick, turn: 0, items };
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    while r.content.ui_rx.recv().is_some() {}
    r
}

#[test]
fn a_copy_in_one_element_pastes_into_another_with_no_pipe_and_no_glue() {
    let mut r = start();
    let [a, b] = r.items;
    // Nothing copied yet: a paste is answered with nothing, at once.
    r.request(ShellRequest::Paste { item: b, seq: 40, mimes: Vec::new() });
    assert_eq!(r.paste_answer("an empty clipboard answers"), (40, b, String::new(), Vec::new()));
    // A copies (Content's id 7, as text); B pastes text: Content is asked for the data once and
    // the paste carries it, named as the paste named the type.
    r.request(ShellRequest::SetSelection { id: 7, mimes: mimes(&[TEXT, "UTF8_STRING"]) });
    r.request(ShellRequest::Paste { item: b, seq: 41, mimes: mimes(&["image/png", "text/plain;CHARSET=UTF-8"]) });
    assert_eq!(r.selection_request("Content is asked for its own data"), (7, TEXT.to_string()));
    r.request(ShellRequest::SelectionData { id: 7, mime: TEXT.into(), data: Arc::from(&b"Buy milk"[..]) });
    assert_eq!(r.paste_answer("B's paste"), (41, b, "text/plain;CHARSET=UTF-8".to_string(), b"Buy milk".to_vec()));
    // A paste that names no type asks for text, the best offered first.
    r.request(ShellRequest::Paste { item: a, seq: 42, mimes: Vec::new() });
    assert_eq!(r.selection_request("text by default"), (7, TEXT.to_string()));
    r.request(ShellRequest::SelectionData { id: 7, mime: TEXT.into(), data: Arc::from(&b"Buy milk"[..]) });
    assert_eq!(r.paste_answer("A's paste").2, TEXT);
    // None of the types asked is offered: nothing, at once, and Content is not asked.
    r.request(ShellRequest::Paste { item: b, seq: 43, mimes: mimes(&["image/png"]) });
    assert_eq!(r.paste_answer("no such type"), (43, b, String::new(), Vec::new()));
    // The primary selection is another selection: nothing is selected, so a middle click pastes
    // nothing; then A selects, and B's middle click pastes that, not the clipboard.
    r.request(ShellRequest::PastePrimary { item: b, seq: 44, mimes: Vec::new() });
    assert_eq!(r.paste_answer("no primary selection"), (44, b, String::new(), Vec::new()));
    r.request(ShellRequest::SetPrimary { id: 8, mimes: mimes(&[TEXT]) });
    r.request(ShellRequest::PastePrimary { item: b, seq: 45, mimes: Vec::new() });
    assert_eq!(r.selection_request("the primary selection's data"), (8, TEXT.to_string()));
    r.request(ShellRequest::SelectionData { id: 8, mime: TEXT.into(), data: Arc::from(&b"milk"[..]) });
    assert_eq!(r.paste_answer("the middle click's paste"), (45, b, TEXT.to_string(), b"milk".to_vec()));
    // Nothing selected any more: the primary selection is empty again, the clipboard as it was.
    r.request(ShellRequest::SetPrimary { id: 8, mimes: Vec::new() });
    r.request(ShellRequest::PastePrimary { item: b, seq: 46, mimes: Vec::new() });
    assert_eq!(r.paste_answer("the selection collapsed"), (46, b, String::new(), Vec::new()));
    // Content never answers a request (the selection is gone on its side): after 2 s the paste
    // is answered with nothing.
    r.request(ShellRequest::Paste { item: b, seq: 47, mimes: Vec::new() });
    assert_eq!(r.selection_request("asked"), (7, TEXT.to_string()));
    let t = Instant::now();
    assert_eq!(r.paste_answer("given up after 2 s"), (47, b, String::new(), Vec::new()));
    assert!(t.elapsed() >= Duration::from_millis(1_500), "not before its time: {:?}", t.elapsed());
    // No glue said it is there: the Stage told nobody of the selections.
    r.barrier();
    assert!(r.told.lock().expect("told").is_empty());
    assert_eq!(r.call(|s| s.clipboard_counts()), [8, 5, 0], "eight pastes answered, five of them with nothing");
    r.stage.stop().expect("clean stop");
}

#[test]
fn programs_and_native_content_paste_from_each_other_through_the_glue() {
    let mut r = start();
    let [a, b] = r.items;
    // A copied before the glue came: when it says it is there, it is told what native content
    // holds; later copies as they happen.
    r.request(ShellRequest::SetSelection { id: 1, mimes: mimes(&[TEXT]) });
    r.barrier();
    r.call(|s| s.share_selections());
    let offers_text = |told: &[ProgramEv], which: bool| matches!(told, [ProgramEv::Selection { primary, mimes: Some(m), .. }] if *primary == which && **m == *mimes(&[TEXT]));
    let told = r.told("the glue hears of the clipboard", |t| !t.is_empty());
    assert!(offers_text(&told, false), "{told:?}");
    r.request(ShellRequest::SetPrimary { id: 2, mimes: mimes(&[TEXT]) });
    let told = r.told("and of the primary selection", |t| !t.is_empty());
    assert!(offers_text(&told, true), "{told:?}");
    // A program pastes the clipboard: the glue hands its pipe over, Content is asked for the data,
    // and a worker writes it and closes the pipe.
    let (mut reader, writer) = std::io::pipe().expect("a pipe");
    r.call(move |s| s.selection_requested(false, TEXT, OwnedFd::from(writer)));
    assert_eq!(r.selection_request("Content is asked for the program"), (1, TEXT.to_string()));
    r.request(ShellRequest::SelectionData { id: 1, mime: TEXT.into(), data: Arc::from(&b"Buy milk"[..]) });
    let mut got = String::new();
    reader.read_to_string(&mut got).expect("the program reads its pipe to the end");
    assert_eq!(got, "Buy milk");
    // A program's middle click, while Content does not answer: its pipe closes empty after 2 s.
    let (mut reader, writer) = std::io::pipe().expect("a pipe");
    r.call(move |s| s.selection_requested(true, TEXT, OwnedFd::from(writer)));
    assert_eq!(r.selection_request("the primary selection for the program"), (2, TEXT.to_string()));
    let mut got = Vec::new();
    reader.read_to_end(&mut got).expect("the pipe closes");
    assert!(got.is_empty());
    // A program copies a picture and text: native content no longer holds the clipboard, and B's
    // paste of a picture asks the glue to read the program's pipe, at most 64 MiB.
    r.call(|s| s.programs_selection(false, Some(mimes(&["TEXT/PLAIN", "image/png"]))));
    r.request(ShellRequest::Paste { item: b, seq: 50, mimes: mimes(&["image/jpeg", "image/png", TEXT]) });
    let told = r.told("the glue is asked to read", |t| !t.is_empty());
    let ticket = match told.as_slice() {
        [ProgramEv::SelectionRead { ticket, primary: false, mime, limit, .. }] if &**mime == "image/png" && *limit == PASTE_LIMIT => *ticket,
        other => panic!("one read of image/png: {other:?}"),
    };
    r.call(move |s| s.selection_read(ticket, Some(Arc::from(&[0x89u8, b'P', b'N', b'G'][..]))));
    assert_eq!(r.paste_answer("the picture"), (50, b, "image/png".to_string(), vec![0x89, b'P', b'N', b'G']));
    // Text from the program, asked for with the program's own spelling of the type; the read
    // fails (the program went away): the paste is answered with nothing.
    r.request(ShellRequest::Paste { item: a, seq: 51, mimes: Vec::new() });
    let told = r.told("a text read", |t| !t.is_empty());
    let ticket = match told.as_slice() {
        [ProgramEv::SelectionRead { ticket, mime, .. }] if &**mime == "TEXT/PLAIN" => *ticket,
        other => panic!("one read of the program's text type: {other:?}"),
    };
    r.call(move |s| s.selection_read(ticket, None));
    assert_eq!(r.paste_answer("a failed read"), (51, a, String::new(), Vec::new()));
    // The primary selection is still native content's; a program then selects, and lets go.
    r.call(|s| s.programs_selection(true, Some(mimes(&["UTF8_STRING"]))));
    r.request(ShellRequest::PastePrimary { item: a, seq: 52, mimes: Vec::new() });
    let told = r.told("a read of the primary selection", |t| !t.is_empty());
    assert!(matches!(told.as_slice(), [ProgramEv::SelectionRead { primary: true, mime, .. }] if &**mime == "UTF8_STRING"), "{told:?}");
    r.call(|s| s.programs_selection(true, None));
    r.request(ShellRequest::PastePrimary { item: a, seq: 53, mimes: Vec::new() });
    // The read the glue never answered is still owed; the new paste finds nothing at once.
    assert_eq!(r.paste_answer("nobody holds the primary selection"), (53, a, String::new(), Vec::new()));
    // Native content copies again: the clipboard is its own, the glue hears it, and a program
    // letting go of what it no longer holds changes nothing.
    r.request(ShellRequest::SetSelection { id: 3, mimes: mimes(&[TEXT]) });
    let told = r.told("the glue hears of the new copy", |t| !t.is_empty());
    assert!(offers_text(&told, false), "{told:?}");
    r.call(|s| s.programs_selection(false, None));
    r.request(ShellRequest::Paste { item: b, seq: 54, mimes: Vec::new() });
    assert_eq!(r.selection_request("native content still holds the clipboard"), (3, TEXT.to_string()));
    r.request(ShellRequest::SelectionData { id: 3, mime: TEXT.into(), data: Arc::from(&b"eggs"[..]) });
    assert_eq!(r.paste_answer("its own copy"), (54, b, TEXT.to_string(), b"eggs".to_vec()));
    assert_eq!(r.call(|s| s.clipboard_counts())[2], 1, "one native selection written to a program");
    r.stage.stop().expect("clean stop");
}
