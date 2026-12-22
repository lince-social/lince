//! A private parent compositor and a real libwayland client. No display,
//! desktop selection, graphics device or clipboard helper from the test host.
use super::{ClipboardEvent, SeatReader, TEXT_MIMES};
use rustix::event::{PollFd, PollFlags, poll};
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New,
    protocol::{
        wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_keyboard, wl_seat,
    },
};

#[derive(Default)]
struct Parent {
    offered: Vec<String>,
    pasted: Option<std::io::PipeReader>,
}

impl GlobalDispatch<wl_seat::WlSeat, ()> for Parent {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        seat: New<wl_seat::WlSeat>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(seat, ())
            .capabilities(wl_seat::Capability::Keyboard);
    }
}

impl GlobalDispatch<wl_data_device_manager::WlDataDeviceManager, ()> for Parent {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        manager: New<wl_data_device_manager::WlDataDeviceManager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(manager, ());
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Parent {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_seat::WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_seat::Request::GetKeyboard { id } = request {
            init.init(id, ())
                .key(123, 1, 46, wl_keyboard::KeyState::Pressed);
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Parent {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_keyboard::WlKeyboard,
        _: wl_keyboard::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for Parent {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_data_device_manager::WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                init.init(id, ());
            }
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                init.init(id, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, ()> for Parent {
    fn request(
        parent: &mut Self,
        _: &Client,
        _: &wl_data_source::WlDataSource,
        request: wl_data_source::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_source::Request::Offer { mime_type } = request {
            parent.offered.push(mime_type);
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for Parent {
    fn request(
        parent: &mut Self,
        client: &Client,
        device: &wl_data_device::WlDataDevice,
        request: wl_data_device::Request,
        _: &(),
        handle: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_device::Request::SetSelection {
            source: Some(source),
            serial,
        } = request
        {
            assert_eq!(serial, 123);
            assert!(parent.offered.iter().any(|mime| mime == "text/plain"));
            let (reader, writer) = std::io::pipe().unwrap();
            source.send("text/plain".into(), writer.as_fd());
            parent.pasted = Some(reader);
            // A second application copies new text while the window is running.
            source.cancelled();
            let offer = client
                .create_resource::<wl_data_offer::WlDataOffer, _, Self>(handle, 3, ())
                .unwrap();
            device.data_offer(&offer);
            offer.offer("text/plain".into());
            device.selection(Some(&offer));
        }
    }
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for Parent {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_data_offer::WlDataOffer,
        request: wl_data_offer::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_offer::Request::Receive { mime_type, fd } = request {
            assert_eq!(mime_type, "text/plain");
            std::fs::File::from(fd).write_all(b"new clipboard").unwrap();
        }
    }
}

#[test]
fn window_copy_reaches_another_app_and_its_next_copy_reaches_the_window() {
    const URL: &str = "https://example.invalid/?code=a%2Bb&state=two";
    let (server, client) = UnixStream::pair().unwrap();
    let mut display = Display::<Parent>::new().unwrap();
    let mut handle = display.handle();
    handle.create_global::<Parent, wl_seat::WlSeat, _>(7, ());
    handle.create_global::<Parent, wl_data_device_manager::WlDataDeviceManager, _>(3, ());
    handle.insert_client(server, Arc::new(())).unwrap();
    let reader = std::thread::spawn(move || {
        let connection = wayland_client::Connection::from_socket(client).unwrap();
        let mut seat = SeatReader::start(connection, vec![], &mut Vec::new()).unwrap();
        seat.queue.roundtrip(&mut seat.state).unwrap();
        seat.offer_clipboard(7, &[TEXT_MIMES[0].into()]);
        seat.queue.roundtrip(&mut seat.state).unwrap();
        answer_from_content(seat.clipboard_event().expect("parent request"), URL);
        assert!(matches!(
            seat.clipboard_event(),
            Some(ClipboardEvent::Cancelled(7))
        ));
        assert!(
            matches!(seat.clipboard_event(), Some(ClipboardEvent::Selection(types)) if types == [Box::from("text/plain")])
        );
        assert!(seat.read_clipboard(8, "text/plain"));
        let mut fds = [PollFd::from_borrowed_fd(
            seat.clipboard_fd().unwrap(),
            PollFlags::IN,
        )];
        assert_eq!(
            poll(&mut fds, Some(&Duration::from_secs(5).try_into().unwrap())).unwrap(),
            1
        );
        assert!(
            matches!(seat.clipboard_event(), Some(ClipboardEvent::Read { ticket: 8, data: Some(bytes) }) if &*bytes == b"new clipboard")
        );
    });
    let mut parent = Parent::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !reader.is_finished() {
        assert!(
            Instant::now() < deadline,
            "the private compositor timed out"
        );
        let mut fds = [PollFd::new(&display, PollFlags::IN)];
        poll(
            &mut fds,
            Some(&Duration::from_millis(50).try_into().unwrap()),
        )
        .unwrap();
        display.dispatch_clients(&mut parent).unwrap();
        display.flush_clients().unwrap();
    }
    reader.join().unwrap();
    let mut pasted = String::new();
    parent.pasted.unwrap().read_to_string(&mut pasted).unwrap();
    assert_eq!(pasted, URL);
}

/// Exercise the same lazy request and response as a field's Ctrl+C and Copy link.
/// A request for an older copy or an unadvertised format must get no data.
fn answer_from_content(event: ClipboardEvent, text: &str) {
    use crate::host::{headless::HeadlessOutput, null::NullHost};
    use crate::stage::{Stage, StageConfig, StageLinks, StageStatus};
    use crate::sync::{ThreadStats, mailbox};
    use lince_wire::UiEvent;

    let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let (tx, _requests) = mailbox(16, None);
    let (_done, rx) = mailbox(16, None);
    let (_ctl, ctl) = mailbox(16, None);
    let (mut stage, _grants) = Stage::new_null(
        NullHost::new(&[HeadlessOutput::reference_e()]).unwrap(),
        StageLinks::new(ends, tx, rx, ctl),
        StageConfig::default(),
        ThreadStats::new(),
        Arc::new(StageStatus::default()),
    )
    .unwrap();
    stage.set_native_selection(false, 7, vec![TEXT_MIMES[0].into()]);
    stage.set_native_selection(true, 9, vec![TEXT_MIMES[0].into()]);
    for (id, mime) in [(6, "text/plain"), (7, "image/png")] {
        let (_reader, writer) = std::io::pipe().unwrap();
        stage.desktop_clipboard_event(ClipboardEvent::Send {
            id,
            mime: mime.into(),
            fd: writer.into(),
        });
        assert!(content.ui_rx.recv().is_none());
    }
    stage.desktop_clipboard_event(event);
    let Some(UiEvent::SelectionRequest { id: 7, mime }) = content.ui_rx.recv() else {
        panic!("the parent paste did not reach Content");
    };
    assert_eq!(&*mime, TEXT_MIMES[0]);
    stage.selection_data(7, &mime, Arc::from(text.as_bytes()));
}
