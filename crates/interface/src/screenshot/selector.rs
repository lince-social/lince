use super::Frame;
use rustix::event::{PollFd, PollFlags, poll};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Stdio;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    protocol::{
        wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{Anchor, Event, ZwlrLayerSurfaceV1},
};

struct Output {
    proxy: wl_output::WlOutput,
    name: String,
    origin: [i32; 2],
}

#[derive(Default)]
struct State {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    shell: Option<ZwlrLayerShellV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    outputs: Vec<Output>,
    sizes: Vec<Option<[i32; 2]>>,
    closed: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        s: &mut Self,
        reg: &wl_registry::WlRegistry,
        e: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = e
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => s.compositor = Some(reg.bind(name, version.min(4), qh, ())),
            "wl_shm" => s.shm = Some(reg.bind(name, 1, qh, ())),
            "zwlr_layer_shell_v1" => s.shell = Some(reg.bind(name, version.min(4), qh, ())),
            "wp_viewporter" => s.viewporter = Some(reg.bind(name, 1, qh, ())),
            "wl_output" => s.outputs.push(Output {
                proxy: reg.bind(name, version.min(4), qh, s.outputs.len()),
                name: String::new(),
                origin: [0; 2],
            }),
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, usize> for State {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        e: wl_output::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            wl_output::Event::Name { name } => s.outputs[*i].name = name,
            wl_output::Event::Geometry { x, y, .. } => s.outputs[*i].origin = [x, y],
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        s: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        e: Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                let size = [width as i32, height as i32];
                s.closed |= width == 0 || height == 0 || s.sizes[*i].is_some_and(|old| old != size);
                s.sizes[*i] = Some(size);
            }
            Event::Closed => s.closed = true,
            _ => {}
        }
    }
}

delegate_noop!(State: ignore ZwlrLayerShellV1);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);

fn geometry(bytes: &[u8]) -> Option<[i32; 4]> {
    let text = std::str::from_utf8(bytes).ok()?.trim();
    let (origin, size) = text.split_once(' ')?;
    let (x, y) = origin.split_once(',')?;
    let (w, h) = size.split_once('x')?;
    let rect = [
        x.parse().ok()?,
        y.parse().ok()?,
        w.parse().ok()?,
        h.parse().ok()?,
    ];
    (rect[2] > 0 && rect[3] > 0).then_some(rect)
}

pub(super) fn select(
    socket: &str,
    frames: &mut [Frame],
    stopped: impl Fn() -> bool,
) -> Result<Option<[i32; 4]>, String> {
    let mut path = PathBuf::from(socket);
    if !path.is_absolute() {
        let base = std::env::var_os("XDG_RUNTIME_DIR").ok_or("Missing runtime directory")?;
        path = PathBuf::from(base).join(path);
    }
    let stream = UnixStream::connect(path).map_err(|e| e.to_string())?;
    let connection = Connection::from_socket(stream).map_err(|e| e.to_string())?;
    let mut queue = connection.new_event_queue::<State>();
    let qh = queue.handle();
    let mut state = State::default();
    connection.display().get_registry(&qh, ());
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    let compositor = state.compositor.take().ok_or("Missing compositor")?;
    let shm = state.shm.take().ok_or("Missing shared memory")?;
    let layers = state.shell.take().ok_or("Missing layer shell")?;
    let viewporter = state.viewporter.take().ok_or("Missing viewporter")?;
    let mut surfaces = Vec::new();
    let empty = compositor.create_region(&qh, ());
    for (i, frame) in frames.iter_mut().enumerate() {
        let output = state
            .outputs
            .iter()
            .find(|o| o.name == frame.name)
            .ok_or_else(|| format!("Display {} disconnected", frame.name))?;
        let [x, y] = output.origin;
        frame.logical = [x, y, 0, 0];
        state.sizes.push(None);
        let surface = compositor.create_surface(&qh, ());
        let layer = layers.get_layer_surface(
            &surface,
            Some(&output.proxy),
            Layer::Overlay,
            "park-screenshot".into(),
            &qh,
            i,
        );
        layer.set_anchor(Anchor::Top | Anchor::Right | Anchor::Bottom | Anchor::Left);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        surface.set_input_region(Some(&empty));
        let viewport = viewporter.get_viewport(&surface, &qh, ());
        surface.commit();
        surfaces.push((surface, viewport, layer));
    }
    empty.destroy();
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    for (i, frame) in frames.iter_mut().enumerate() {
        if stopped() || state.closed {
            return Ok(None);
        }
        let [width, height] = state.sizes[i].ok_or("No size for the frozen display")?;
        frame.logical[2..].copy_from_slice(&[width, height]);
        let (surface, viewport, _) = &surfaces[i];
        viewport.set_destination(width, height);
        let fd = rustix::fs::memfd_create(c"park-screenshot", rustix::fs::MemfdFlags::CLOEXEC)
            .map_err(|e| e.to_string())?;
        let mut file = File::from(fd);
        file.write_all(frame.bgra.as_raw())
            .map_err(|e| e.to_string())?;
        let (w, h) = (frame.bgra.width() as i32, frame.bgra.height() as i32);
        let pool = shm.create_pool(file.as_fd(), w * h * 4, &qh, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Xrgb8888, &qh, ());
        pool.destroy();
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
    }
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    if stopped() || state.closed {
        return Ok(None);
    }
    let mut command = crate::launch::direct("slurp", &[], None, socket, None);
    command.env_remove("WAYLAND_SOCKET").stdout(Stdio::piped());
    let mut child =
        crate::launch::at_base(|| command.spawn()).map_err(|e| format!("slurp: {e}"))?;
    loop {
        if stopped() || state.closed || queue.dispatch_pending(&mut state).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let output = child.wait_with_output().map_err(|e| e.to_string())?;
                return Ok(geometry(&output.stdout));
            }
            Ok(Some(_)) => return Ok(None),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
            Ok(None) => {
                if let Some(read) = queue.prepare_read() {
                    let mut fds = [PollFd::from_borrowed_fd(
                        read.connection_fd(),
                        PollFlags::IN,
                    )];
                    let timeout = rustix::time::Timespec {
                        tv_sec: 0,
                        tv_nsec: 12_000_000,
                    };
                    match poll(&mut fds, Some(&timeout)) {
                        Ok(0) | Err(rustix::io::Errno::INTR) => {}
                        Ok(_) => state.closed |= read.read().is_err(),
                        Err(_) => state.closed = true,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slurp_geometry_can_start_on_a_monitor_to_the_left() {
        assert_eq!(geometry(b"-1200,6 350x210\n"), Some([-1200, 6, 350, 210]));
        assert_eq!(geometry(b"0,0 0x100"), None);
        assert_eq!(geometry(b""), None);
    }
}
