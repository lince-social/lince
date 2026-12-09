//! An output's new mode and scale reach the programs bound to it: `wl_output` tells the new
//! current mode and scale, then `done`; `xdg_output` the new logical size (the Stage's output
//! resized: the nested host's window, a mode set).

mod common;

use std::os::unix::net::UnixStream;

use common::{Harness, output_desc};
use lince_compositor::ClientCaps;
use wayland_client::protocol::{wl_callback, wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};

/// What the program was told of the output.
#[derive(Default)]
struct Told {
    output: Option<wl_output::WlOutput>,
    manager: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    /// The current mode and scale at each `wl_output.done`.
    mode: Option<(i32, i32)>,
    scale: i32,
    done: Vec<((i32, i32), i32)>,
    /// Each `xdg_output.logical_size`.
    logical: Vec<(i32, i32)>,
    synced: u32,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Told {
    fn event(
        t: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_output" if t.output.is_none() => {
                t.output = Some(registry.bind(name, version.min(4), qh, ()));
            }
            "zxdg_output_manager_v1" => {
                t.manager = Some(registry.bind(name, version.min(3), qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for Told {
    fn event(
        t: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => t.mode = Some((width, height)),
            wl_output::Event::Scale { factor } => t.scale = factor,
            wl_output::Event::Done => t.done.push((t.mode.unwrap_or_default(), t.scale)),
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_manager_v1::ZxdgOutputManagerV1, ()> for Told {
    fn event(
        _: &mut Self,
        _: &zxdg_output_manager_v1::ZxdgOutputManagerV1,
        _: zxdg_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, ()> for Told {
    fn event(
        t: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_output_v1::Event::LogicalSize { width, height } = event {
            t.logical.push((width, height));
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Told {
    fn event(
        t: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            t.synced += 1;
        }
    }
}

/// A program on a socket of its own, with what it was told.
struct Program {
    conn: Connection,
    queue: EventQueue<Told>,
    qh: QueueHandle<Told>,
    told: Told,
}

impl Program {
    fn connect(h: &mut Harness) -> Program {
        let (server, client) = UnixStream::pair().expect("socketpair");
        server.set_nonblocking(true).expect("nonblocking");
        client.set_nonblocking(true).expect("nonblocking");
        h.comp
            .insert_client(server, ClientCaps::none())
            .expect("insert client");
        let conn = Connection::from_socket(client).expect("connection");
        let queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut p = Program {
            conn,
            queue,
            qh,
            told: Told::default(),
        };
        p.roundtrip(h);
        p.roundtrip(h);
        p
    }

    /// Flushes the compositor and the program until the program's sync comes back.
    fn roundtrip(&mut self, h: &mut Harness) {
        let want = self.told.synced + 1;
        self.conn.display().sync(&self.qh, ());
        for _ in 0..500 {
            self.conn.flush().expect("client flush");
            h.comp.dispatch().expect("dispatch");
            h.comp.flush();
            self.read();
            if self.told.synced >= want {
                break;
            }
        }
        assert!(self.told.synced >= want, "the sync came back");
    }

    fn read(&mut self) {
        loop {
            self.queue
                .dispatch_pending(&mut self.told)
                .expect("dispatch pending");
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            match guard.read() {
                Ok(_) => continue,
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock =>
                {
                    break;
                }
                Err(e) => panic!("client read failed: {e}"),
            }
        }
        self.queue
            .dispatch_pending(&mut self.told)
            .expect("dispatch pending");
    }
}

#[test]
fn a_changed_output_tells_its_new_mode_scale_and_logical_size() {
    let mut h = Harness::new();
    let mut p = Program::connect(&mut h);
    let (Some(output), Some(manager)) = (p.told.output.clone(), p.told.manager.clone()) else {
        panic!("wl_output and zxdg_output_manager_v1 are offered");
    };
    manager.get_xdg_output(&output, &p.qh, ());
    p.roundtrip(&mut h);
    assert_eq!(
        p.told.done.last(),
        Some(&((1920, 1080), 1)),
        "as it started"
    );
    assert_eq!(p.told.logical.last(), Some(&(1920, 1080)), "as it started");

    let mut desc = output_desc();
    desc.mode = [2560, 1440];
    desc.scale = 2.0;
    h.comp.update_output(h.output, desc);
    p.roundtrip(&mut h);
    assert_eq!(
        p.told.done.last(),
        Some(&((2560, 1440), 2)),
        "the new mode and scale, then done: {:?}",
        p.told.done
    );
    assert_eq!(
        p.told.logical.last(),
        Some(&(1280, 720)),
        "the new logical size: {:?}",
        p.told.logical
    );
}
