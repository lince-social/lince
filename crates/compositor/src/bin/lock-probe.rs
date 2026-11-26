//! A Wayland program that takes the pointer as a game does, to check game input end to end
//! (HANDOFF §7): at its first left click (or at once with `--at-start`) it locks the pointer
//! (`--confine`: confines it to its surface) and reads relative motion; after `--release-after N`
//! relative motions it lets go of the lock, as a game opening its menu does. Every event is a JSON
//! line on standard output; the last line is a summary.
//!
//! ```text
//! lock-probe [--seconds S] [--size WxH] [--at-start] [--confine] [--release-after N]
//! ```
//!
//! It takes the size the compositor configures, unless `--size` gives one.
//!
//! The summary counts what a compositor must get right: the lock activated, every relative
//! motion arrived (their sums, accelerated and not), no absolute motion while locked (the cursor
//! stays), and motion again once the lock is gone.

use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::pointer_constraints::zv1::client::{zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1};
use wayland_protocols::wp::relative_pointer::zv1::client::{zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const BTN_LEFT: u32 = 0x110;

#[derive(Default)]
struct Probe {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    relative_manager: Option<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
    constraints: Option<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1>,
    configured: Option<(u32, i32, i32)>,
    closed: bool,
    started: Option<Instant>,
    /// The constraint is active now.
    held: bool,
    /// A left click asked for the constraint (taken in the main loop).
    want: bool,
    stats: Stats,
}

#[derive(Default)]
struct Stats {
    enters: u32,
    leaves: u32,
    motions: u32,
    motions_held: u32,
    motions_after_release: u32,
    buttons: u32,
    activations: u32,
    ends: u32,
    relative: u32,
    relative_held: u32,
    sum: [f64; 2],
    sum_unaccel: [f64; 2],
    first_activation_ms: Option<f64>,
    released: bool,
}

impl Probe {
    fn ms(&self) -> f64 {
        self.started.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1e3)
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for Probe {
    fn event(p: &mut Self, reg: &wl_registry::WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            match interface.as_str() {
                "wl_compositor" => p.compositor = Some(reg.bind(name, version.min(4), qh, ())),
                "wl_shm" => p.shm = Some(reg.bind(name, 1, qh, ())),
                "xdg_wm_base" => p.wm = Some(reg.bind(name, 1, qh, ())),
                "wl_seat" => p.seat = Some(reg.bind(name, version.min(5), qh, ())),
                "zwp_relative_pointer_manager_v1" => p.relative_manager = Some(reg.bind(name, 1, qh, ())),
                "zwp_pointer_constraints_v1" => p.constraints = Some(reg.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Probe {
    fn event(_: &mut Self, wm: &xdg_wm_base::XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Probe {
    fn event(p: &mut Self, _: &xdg_surface::XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = event {
            let (w, h) = p.configured.map(|(_, w, h)| (w, h)).unwrap_or((0, 0));
            p.configured = Some((serial, w, h));
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Probe {
    fn event(p: &mut Self, _: &xdg_toplevel::XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                let serial = p.configured.map(|(s, ..)| s).unwrap_or(0);
                p.configured = Some((serial, width, height));
            }
            xdg_toplevel::Event::Close => p.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Probe {
    fn event(p: &mut Self, _: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let t = p.ms();
        match event {
            wl_pointer::Event::Enter { surface_x, surface_y, .. } => {
                p.stats.enters += 1;
                println!("{{\"ms\":{t:.3},\"event\":\"enter\",\"at\":[{surface_x},{surface_y}]}}");
            }
            wl_pointer::Event::Leave { .. } => {
                p.stats.leaves += 1;
                println!("{{\"ms\":{t:.3},\"event\":\"leave\"}}");
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                p.stats.motions += 1;
                if p.held {
                    p.stats.motions_held += 1;
                    println!("{{\"ms\":{t:.3},\"event\":\"motion while held\",\"at\":[{surface_x},{surface_y}]}}");
                }
                if p.stats.released {
                    p.stats.motions_after_release += 1;
                }
            }
            wl_pointer::Event::Button { button, state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } => {
                p.stats.buttons += 1;
                println!("{{\"ms\":{t:.3},\"event\":\"press\",\"button\":{button}}}");
                if button == BTN_LEFT && p.stats.activations == 0 {
                    p.want = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for Probe {
    fn event(p: &mut Self, _: &zwp_relative_pointer_v1::ZwpRelativePointerV1, event: zwp_relative_pointer_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, dx_unaccel, dy_unaccel, .. } = event {
            p.stats.relative += 1;
            if p.held {
                p.stats.relative_held += 1;
            }
            p.stats.sum[0] += dx;
            p.stats.sum[1] += dy;
            p.stats.sum_unaccel[0] += dx_unaccel;
            p.stats.sum_unaccel[1] += dy_unaccel;
        }
    }
}

fn activated(p: &mut Probe, on: bool, what: &str) {
    let t = p.ms();
    p.held = on;
    if on {
        p.stats.activations += 1;
        p.stats.first_activation_ms.get_or_insert(t);
    } else {
        p.stats.ends += 1;
    }
    println!("{{\"ms\":{t:.3},\"event\":\"{what}\"}}");
}

impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for Probe {
    fn event(p: &mut Self, _: &zwp_locked_pointer_v1::ZwpLockedPointerV1, event: zwp_locked_pointer_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zwp_locked_pointer_v1::Event::Locked => activated(p, true, "locked"),
            zwp_locked_pointer_v1::Event::Unlocked => activated(p, false, "unlocked"),
            _ => {}
        }
    }
}

impl Dispatch<zwp_confined_pointer_v1::ZwpConfinedPointerV1, ()> for Probe {
    fn event(p: &mut Self, _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1, event: zwp_confined_pointer_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zwp_confined_pointer_v1::Event::Confined => activated(p, true, "confined"),
            zwp_confined_pointer_v1::Event::Unconfined => activated(p, false, "unconfined"),
            _ => {}
        }
    }
}

delegate_noop!(Probe: ignore wl_compositor::WlCompositor);
delegate_noop!(Probe: ignore wl_shm::WlShm);
delegate_noop!(Probe: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Probe: ignore wl_buffer::WlBuffer);
delegate_noop!(Probe: ignore wl_surface::WlSurface);
delegate_noop!(Probe: ignore wl_seat::WlSeat);
delegate_noop!(Probe: ignore zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1);
delegate_noop!(Probe: ignore zwp_pointer_constraints_v1::ZwpPointerConstraintsV1);

enum Held {
    Lock(zwp_locked_pointer_v1::ZwpLockedPointerV1),
    Confine(zwp_confined_pointer_v1::ZwpConfinedPointerV1),
}

fn main() {
    let mut seconds = 20.0f64;
    let (mut w, mut h) = (640i32, 400i32);
    let mut fixed = false;
    let (mut at_start, mut confine) = (false, false);
    let mut release_after: Option<u32> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seconds" => seconds = args.next().and_then(|s| s.parse().ok()).unwrap_or(seconds),
            "--size" => {
                if let Some((a, b)) = args.next().as_deref().and_then(|s| s.split_once('x')) {
                    w = a.parse().unwrap_or(w);
                    h = b.parse().unwrap_or(h);
                    fixed = true;
                }
            }
            "--at-start" => at_start = true,
            "--confine" => confine = true,
            "--release-after" => release_after = args.next().and_then(|s| s.parse().ok()),
            _ => {}
        }
    }
    let conn = Connection::connect_to_env().expect("WAYLAND_DISPLAY");
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut p = Probe { started: Some(Instant::now()), ..Probe::default() };
    queue.roundtrip(&mut p).expect("registry");
    queue.roundtrip(&mut p).expect("globals");
    let (Some(compositor), Some(shm), Some(wm), Some(seat), Some(relative), Some(constraints)) =
        (p.compositor.clone(), p.shm.clone(), p.wm.clone(), p.seat.clone(), p.relative_manager.clone(), p.constraints.clone())
    else {
        eprintln!("lock-probe: wl_compositor, wl_shm, xdg_wm_base, wl_seat, zwp_relative_pointer_manager_v1 and zwp_pointer_constraints_v1 are needed");
        std::process::exit(2);
    };
    let pointer = seat.get_pointer(&qh, ());
    let _relative = relative.get_relative_pointer(&pointer, &qh, ());
    let surface = compositor.create_surface(&qh, ());
    let xdg = wm.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_title("lock-probe".into());
    toplevel.set_app_id("lock-probe".into());
    surface.commit();
    while p.configured.is_none() {
        queue.blocking_dispatch(&mut p).expect("configure");
    }
    let (serial, cw, ch) = p.configured.unwrap_or((0, 0, 0));
    // The compositor's size unless one was given.
    if cw > 0 && ch > 0 && !fixed {
        (w, h) = (cw, ch);
    }
    xdg.ack_configure(serial);
    // One buffer, drawn once: what is measured is input, not frames.
    let stride = w * 4;
    let size = (stride * h) as usize;
    let fd = rustix::fs::memfd_create("lock-probe", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    rustix::fs::ftruncate(&fd, size as u64).expect("pool size");
    let file = std::fs::File::from(fd);
    std::os::unix::fs::FileExt::write_all_at(&file, &vec![0x50u8; size], 0).expect("fill");
    let pool = shm.create_pool(file.as_fd(), size as i32, &qh, ());
    let buffer = pool.create_buffer(0, w, h, stride, wl_shm::Format::Xrgb8888, &qh, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.damage_buffer(0, 0, w, h);
    surface.commit();
    p.want = at_start;
    let mut held: Option<Held> = None;
    let deadline = Instant::now() + Duration::from_secs_f64(seconds);
    while Instant::now() < deadline && !p.closed {
        if p.want && held.is_none() && !p.stats.released {
            p.want = false;
            held = Some(if confine {
                Held::Confine(constraints.confine_pointer(&surface, &pointer, None, zwp_pointer_constraints_v1::Lifetime::Persistent, &qh, ()))
            } else {
                Held::Lock(constraints.lock_pointer(&surface, &pointer, None, zwp_pointer_constraints_v1::Lifetime::Persistent, &qh, ()))
            });
            println!("{{\"ms\":{:.3},\"event\":\"asked\",\"kind\":\"{}\"}}", p.ms(), if confine { "confine" } else { "lock" });
        }
        if release_after.is_some_and(|n| p.stats.relative_held >= n)
            && let Some(c) = held.take()
        {
            match c {
                Held::Lock(l) => l.destroy(),
                Held::Confine(c) => c.destroy(),
            }
            p.held = false;
            p.stats.released = true;
            println!("{{\"ms\":{:.3},\"event\":\"released\"}}", p.ms());
        }
        conn.flush().expect("flush");
        // Wake at least every 50 ms to keep the deadline.
        if let Some(guard) = queue.prepare_read() {
            let fd = guard.connection_fd();
            let mut pfd = [rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN)];
            let ready = rustix::event::poll(&mut pfd, Some(&rustix::time::Timespec { tv_sec: 0, tv_nsec: 50_000_000 })).unwrap_or(0);
            if ready > 0 {
                let _ = guard.read();
            }
        }
        queue.dispatch_pending(&mut p).expect("dispatch");
    }
    let s = &p.stats;
    println!(
        "{{\"summary\":true,\"kind\":\"{}\",\"enters\":{},\"leaves\":{},\"motions\":{},\"motions_held\":{},\"motions_after_release\":{},\"buttons\":{},\
\"activations\":{},\"ends\":{},\"first_activation_ms\":{},\"relative\":{},\"relative_held\":{},\"sum\":[{:.3},{:.3}],\"sum_unaccel\":[{:.3},{:.3}],\"released\":{}}}",
        if confine { "confine" } else { "lock" },
        s.enters,
        s.leaves,
        s.motions,
        s.motions_held,
        s.motions_after_release,
        s.buttons,
        s.activations,
        s.ends,
        s.first_activation_ms.map_or("null".to_string(), |t| format!("{t:.3}")),
        s.relative,
        s.relative_held,
        s.sum[0],
        s.sum[1],
        s.sum_unaccel[0],
        s.sum_unaccel[1],
        s.released,
    );
}
