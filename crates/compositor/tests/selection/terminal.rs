use super::*;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
use std::io::{IoSliceMut, Write};
use std::mem::MaybeUninit;
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command};
use std::time::Duration;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::ExtDataControlDeviceV1;

struct Terminal {
    process: Child,
    channel: UnixStream,
    window: Client,
    id: SurfaceId,
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.channel.shutdown(Shutdown::Both);
        let _ = self.process.wait();
    }
}

fn connected(h: &mut Harness, channel: &UnixStream) -> Client {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut ancillary = RecvAncillaryBuffer::new(&mut space);
    recvmsg(
        channel,
        &mut [IoSliceMut::new(&mut [0])],
        &mut ancillary,
        RecvFlags::CMSG_CLOEXEC,
    )
    .expect("Wayland connection from the terminal or its foreground job");
    let Some(RecvAncillaryMessage::ScmRights(mut fds)) = ancillary.drain().next() else {
        panic!("missing client socket");
    };
    let stream = UnixStream::from(fds.next().unwrap());
    let start = h.events.len();
    h.pump();
    let id = h.events[start..]
        .iter()
        .find_map(|e| match e {
            Event::ClientConnected { client } => Some(*client),
            _ => None,
        })
        .expect("accepted on the public socket");
    h.connected_client(stream, id)
}

impl Terminal {
    fn start() -> (Harness, Self) {
        let socket = format!(
            "lince-selection-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        );
        let mut h = Harness::with_config(Config {
            socket: SocketConfig::Named(socket.clone()),
            socket_caps: ClientCaps::none(),
            ..Config::default()
        });
        let (channel, peer) = UnixStream::pair().unwrap();
        channel
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let process = Command::new("python3")
            .args(["-I", "-c", include_str!("peers.py"), &socket])
            .stdin(OwnedFd::from(peer))
            .spawn()
            .expect("terminal and foreground job");
        let mut window = connected(&mut h, &channel);
        assert!(window.state.g.control.is_none());
        let _keyboard = window.keyboard();
        let (_, _, id) = mapped_window(&mut h, &mut window);
        h.comp.set_keyboard_focus(Some(id));
        h.deliver(&mut [&mut window]);
        (
            h,
            Self {
                process,
                channel,
                window,
                id,
            },
        )
    }

    fn job(&self, h: &mut Harness) -> (Client, ExtDataControlDeviceV1) {
        let mut client = self.connect(h);
        let device = client.control_device();
        h.roundtrip(&mut [&mut client]);
        (client, device)
    }

    fn connect(&self, h: &mut Harness) -> Client {
        (&self.channel).write_all(b"+").unwrap();
        connected(h, &self.channel)
    }
}

fn copy_text(job: &mut Client, device: &ExtDataControlDeviceV1, text: &str) {
    let source = job.control_source();
    for mime in [TEXT, "text/plain", "STRING", "UTF8_STRING", "TEXT"] {
        source.offer(mime.into());
    }
    job.state.source_data = text.as_bytes().to_vec();
    device.set_selection(Some(&source));
}

#[test]
fn codex_selection_can_be_the_first_copy_and_paste_into_a_different_window() {
    const LEFT: u32 = 0x110;
    let (mut h, mut terminal) = Terminal::start();
    let _pointer = terminal.window.pointer();
    h.roundtrip(&mut [&mut terminal.window]);
    h.comp.pointer_motion(Some((terminal.id, [5.0, 10.0])), 1);
    h.comp.pointer_button(LEFT, true, 2);
    h.comp.pointer_motion(Some((terminal.id, [75.0, 20.0])), 3);
    h.comp.pointer_button(LEFT, false, 4);
    h.deliver(&mut [&mut terminal.window]);
    assert!(matches!(
        terminal.window.state.buttons.as_slice(),
        [(_, LEFT, 1), (_, LEFT, 0)]
    ));
    let (mut job, device) = terminal.job(&mut h);
    assert!(job.state.control_selection.is_none());
    let text = "uma seleção\nsecond line";
    copy_text(&mut job, &device, text);
    h.roundtrip(&mut [&mut job]);
    assert!(job.state.source_events.is_empty());

    let mut browser = h.client(ClientCaps::none());
    let _data = browser.data_device();
    let (_, _, id) = mapped_window(&mut h, &mut browser);
    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut browser, &mut job]);
    let offer = browser.state.selection.as_ref().unwrap();
    let (r, w) = pipe();
    offer.receive(TEXT.into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut browser, &mut job]);
    assert_eq!(read_all(r), text.as_bytes());
    assert!(job.state.control_selection.is_none());
}

#[test]
fn codex_can_paste_a_screenshot_then_replace_it_by_selection_and_ctrl_shift_c() {
    let (mut h, mut terminal) = Terminal::start();
    let _data = terminal.window.data_device();
    h.comp
        .set_selection(SelectionKind::Clipboard, vec!["image/png".into()]);
    let (mut first, device) = terminal.job(&mut h);
    let image = first.state.control_selection.clone().unwrap();
    paste_native_png(&mut h, &mut first);
    copy_text(&mut first, &device, "on selection");
    h.roundtrip(&mut [&mut first, &mut terminal.window]);
    assert!(
        first.state.source_events.is_empty(),
        "foreground copy was cancelled"
    );
    assert_eq!(
        first.state.control_selection.as_ref().unwrap().id(),
        image.id()
    );

    copy_shortcut(&mut h, &mut terminal.window, CTRL_SHIFT_C);
    let (mut next, second) = terminal.job(&mut h);
    copy_text(&mut next, &second, "second selection");
    h.roundtrip(&mut [&mut next, &mut first, &mut terminal.window]);
    assert_eq!(first.state.source_events, ["cancelled"]);
    assert!(next.state.source_events.is_empty());
    let (r, w) = pipe();
    terminal
        .window
        .state
        .selection
        .as_ref()
        .unwrap()
        .receive("text/plain".into(), w.as_fd());
    drop(w);
    h.roundtrip(&mut [&mut terminal.window, &mut next]);
    assert_eq!(read_all(r), b"second selection");
}

#[test]
fn firefox_text_pastes_through_the_terminal_and_directly_into_its_foreground_job() {
    let (mut h, mut terminal) = Terminal::start();
    let _data = terminal.window.data_device();
    let mut browser = h.client(ClientCaps::none());
    let _keyboard = browser.keyboard();
    let device = browser.data_device();
    let (_, _, id) = mapped_window(&mut h, &mut browser);
    h.comp.set_keyboard_focus(Some(id));
    h.deliver(&mut [&mut browser, &mut terminal.window]);
    assert!(terminal.connect(&mut h).state.g.control.is_none());
    let serial = copy_shortcut(&mut h, &mut browser, CTRL_C);
    let source = browser.data_source();
    source.offer("text/html".into());
    source.offer(TEXT.into());
    browser.state.source_data = "seleção no navegador".as_bytes().to_vec();
    device.set_selection(Some(&source), serial);
    h.roundtrip(&mut [&mut browser]);

    h.comp.set_keyboard_focus(Some(terminal.id));
    h.deliver(&mut [&mut browser, &mut terminal.window]);
    let (mut job, _device) = terminal.job(&mut h);
    let (regular, a) = pipe();
    let (direct, b) = pipe();
    terminal
        .window
        .state
        .selection
        .as_ref()
        .unwrap()
        .receive(TEXT.into(), a.as_fd());
    job.state
        .control_selection
        .as_ref()
        .unwrap()
        .receive(TEXT.into(), b.as_fd());
    drop((a, b));
    h.roundtrip(&mut [&mut terminal.window, &mut job, &mut browser]);
    assert_eq!(read_all(regular), browser.state.source_data);
    assert_eq!(read_all(direct), browser.state.source_data);
}

#[test]
fn a_terminal_job_cannot_clear_the_clipboard_or_publish_non_text() {
    let (mut h, terminal) = Terminal::start();
    h.comp
        .set_selection(SelectionKind::Clipboard, vec!["image/png".into()]);
    let (mut job, device) = terminal.job(&mut h);
    h.take();
    device.set_selection(None);
    for types in [&[][..], &["image/png"], &[TEXT, "text/html"]] {
        let source = job.control_source();
        for mime in types {
            source.offer((*mime).into());
        }
        device.set_selection(Some(&source));
    }
    h.roundtrip(&mut [&mut job]);
    assert_eq!(job.state.source_events, ["cancelled"; 3]);
    assert!(
        !h.take()
            .iter()
            .any(|e| matches!(e, Event::SelectionChanged { .. }))
    );
    paste_native_png(&mut h, &mut job);
}

fn assert_access_expires(change: impl FnOnce(&mut Harness, &mut Terminal)) {
    let (mut h, mut terminal) = Terminal::start();
    h.comp
        .set_selection(SelectionKind::Clipboard, vec![TEXT.into()]);
    let (mut job, device) = terminal.job(&mut h);
    let old = job.state.control_selection.clone().unwrap();
    change(&mut h, &mut terminal);
    h.take();
    let (r, w) = pipe();
    old.receive(TEXT.into(), w.as_fd());
    drop(w);
    copy_text(&mut job, &device, "too late");
    h.roundtrip(&mut [&mut job]);
    assert_eq!(job.state.source_events, ["cancelled"]);
    assert_eq!(job.state.control_selection.as_ref().unwrap().id(), old.id());
    assert!(!h.take().iter().any(|e| matches!(
        e,
        Event::SelectionChanged { .. } | Event::SelectionRequested { .. }
    )));
    assert!(read_all(r).is_empty());
}

#[test]
fn an_old_connection_cannot_follow_or_overwrite_a_newer_selection() {
    assert_access_expires(|h, _| {
        h.comp
            .set_selection(SelectionKind::Clipboard, vec!["image/png".into()]);
    });
}

#[test]
fn regaining_focus_does_not_revive_a_terminal_connection() {
    assert_access_expires(|h, terminal| {
        h.comp.set_keyboard_focus(None);
        h.comp.set_keyboard_focus(Some(terminal.id));
    });
}

#[test]
fn a_connection_cannot_outlive_the_foreground_job() {
    assert_access_expires(|_, terminal| {
        terminal.channel.shutdown(Shutdown::Write).unwrap();
        assert!(terminal.process.wait().unwrap().success());
    });
}

#[test]
fn lock_denies_both_open_and_new_terminal_connections() {
    assert_access_expires(|h, terminal| {
        let mut locker = h.client(ClientCaps::all());
        let _lock = locker
            .state
            .g
            .lock_manager
            .as_ref()
            .unwrap()
            .lock(&locker.qh, ());
        h.roundtrip(&mut [&mut locker]);
        assert!(h.comp.is_locked());
        assert!(terminal.connect(h).state.g.control.is_none());
    });
}
