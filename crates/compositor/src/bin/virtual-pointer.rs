//! Drives the pointer of a compositor of its own through `zwlr_virtual_pointer_v1`, for checks
//! that need device motion without touching a real device or the desktop's own pointer: point it
//! at a nested compositor (`WAYLAND_DISPLAY` of a nested Niri), never at the desktop's.
//!
//! ```text
//! virtual-pointer STEP...
//!   abs X Y W H          move to (X, Y) of a W × H extent (the output)
//!   rel DX DY            one relative motion
//!   burst N DX DY HZ     N relative motions of (DX, DY) at HZ per second
//!   click                press and release the left button
//!   press / release      hold across motion and waits, or end the drag
//!   clicks N HZ          N clicks at HZ per second
//!   wheel N HZ           N wheel steps at HZ per second (negative scrolls up)
//!   click-burst N DX DY  a press, N relative motions of (DX, DY) and the release, written at
//!                        once: the compositor reads them as one batch
//!   wait MS              pause
//! ```
//!
//! Prints one JSON line per step with the time it was sent.

use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1, zwlr_virtual_pointer_v1,
};

const BTN_LEFT: u32 = 0x110;

#[derive(Default)]
struct Driver {
    seat: Option<wl_seat::WlSeat>,
    manager: Option<zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Driver {
    fn event(
        d: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_seat" if d.seat.is_none() => d.seat = Some(reg.bind(name, 1, qh, ())),
                "zwlr_virtual_pointer_manager_v1" => d.manager = Some(reg.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

delegate_noop!(Driver: ignore wl_seat::WlSeat);
delegate_noop!(Driver: ignore zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1);
delegate_noop!(Driver: ignore zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1);

fn num<T: std::str::FromStr>(args: &mut impl Iterator<Item = String>, what: &str) -> T {
    match args.next().and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => {
            eprintln!("virtual-pointer: {what} expected");
            std::process::exit(2);
        }
    }
}

fn main() {
    let conn = Connection::connect_to_env().expect("WAYLAND_DISPLAY");
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut d = Driver::default();
    queue.roundtrip(&mut d).expect("registry");
    let Some(manager) = d.manager.clone() else {
        eprintln!("virtual-pointer: the compositor offers no zwlr_virtual_pointer_manager_v1");
        std::process::exit(2);
    };
    let pointer = manager.create_virtual_pointer(d.seat.as_ref(), &qh, ());
    let started = Instant::now();
    let ms = |t: Instant| t.duration_since(started).as_secs_f64() * 1e3;
    let stamp = || started.elapsed().as_millis() as u32;
    let flush = |conn: &Connection| conn.flush().expect("flush");
    let mut args = std::env::args().skip(1);
    while let Some(step) = args.next() {
        match step.as_str() {
            "abs" => {
                let (x, y, w, h): (u32, u32, u32, u32) = (
                    num(&mut args, "X"),
                    num(&mut args, "Y"),
                    num(&mut args, "W"),
                    num(&mut args, "H"),
                );
                pointer.motion_absolute(stamp(), x, y, w, h);
                pointer.frame();
                flush(&conn);
                println!(
                    "{{\"ms\":{:.3},\"step\":\"abs\",\"at\":[{x},{y}],\"extent\":[{w},{h}]}}",
                    ms(Instant::now())
                );
            }
            "rel" => {
                let (dx, dy): (f64, f64) = (num(&mut args, "DX"), num(&mut args, "DY"));
                pointer.motion(stamp(), dx, dy);
                pointer.frame();
                flush(&conn);
                println!(
                    "{{\"ms\":{:.3},\"step\":\"rel\",\"d\":[{dx},{dy}]}}",
                    ms(Instant::now())
                );
            }
            "burst" => {
                let (n, dx, dy, hz): (u32, f64, f64, f64) = (
                    num(&mut args, "N"),
                    num(&mut args, "DX"),
                    num(&mut args, "DY"),
                    num(&mut args, "HZ"),
                );
                let period = Duration::from_secs_f64(1.0 / hz.max(1.0));
                let t0 = Instant::now();
                for k in 0..n {
                    pointer.motion(stamp(), dx, dy);
                    pointer.frame();
                    flush(&conn);
                    let next = t0 + period * (k + 1);
                    if let Some(d) = next.checked_duration_since(Instant::now()) {
                        std::thread::sleep(d);
                    }
                }
                println!(
                    "{{\"ms\":{:.3},\"step\":\"burst\",\"n\":{n},\"d\":[{dx},{dy}],\"hz\":{hz},\"took_ms\":{:.3}}}",
                    ms(Instant::now()),
                    t0.elapsed().as_secs_f64() * 1e3
                );
            }
            "press" | "release" => {
                let state = if step == "press" {
                    wl_pointer::ButtonState::Pressed
                } else {
                    wl_pointer::ButtonState::Released
                };
                pointer.button(stamp(), BTN_LEFT, state);
                pointer.frame();
                flush(&conn);
                println!("{{\"ms\":{:.3},\"step\":\"{step}\"}}", ms(Instant::now()));
            }
            "click" => {
                pointer.button(stamp(), BTN_LEFT, wl_pointer::ButtonState::Pressed);
                pointer.frame();
                flush(&conn);
                std::thread::sleep(Duration::from_millis(30));
                pointer.button(stamp(), BTN_LEFT, wl_pointer::ButtonState::Released);
                pointer.frame();
                flush(&conn);
                println!("{{\"ms\":{:.3},\"step\":\"click\"}}", ms(Instant::now()));
            }
            "clicks" => {
                let (n, hz): (u32, f64) = (num(&mut args, "N"), num(&mut args, "HZ"));
                let period = Duration::from_secs_f64(1.0 / hz.max(1.0));
                let t0 = Instant::now();
                for k in 0..n {
                    pointer.button(stamp(), BTN_LEFT, wl_pointer::ButtonState::Pressed);
                    pointer.frame();
                    flush(&conn);
                    std::thread::sleep(Duration::from_millis(15).min(period / 2));
                    pointer.button(stamp(), BTN_LEFT, wl_pointer::ButtonState::Released);
                    pointer.frame();
                    flush(&conn);
                    if let Some(d) = (t0 + period * (k + 1)).checked_duration_since(Instant::now())
                    {
                        std::thread::sleep(d);
                    }
                }
                println!(
                    "{{\"ms\":{:.3},\"step\":\"clicks\",\"n\":{n},\"hz\":{hz}}}",
                    ms(Instant::now())
                );
            }
            "wheel" => {
                let (n, hz): (i32, f64) = (num(&mut args, "N"), num(&mut args, "HZ"));
                let period = Duration::from_secs_f64(1.0 / hz.max(1.0));
                let t0 = Instant::now();
                let direction = n.signum();
                for k in 0..n.unsigned_abs() {
                    pointer.axis_source(wl_pointer::AxisSource::Wheel);
                    pointer.axis_discrete(
                        stamp(),
                        wl_pointer::Axis::VerticalScroll,
                        15.0 * f64::from(direction),
                        direction,
                    );
                    pointer.frame();
                    flush(&conn);
                    if let Some(d) = (t0 + period * (k + 1)).checked_duration_since(Instant::now())
                    {
                        std::thread::sleep(d);
                    }
                }
                println!(
                    "{{\"ms\":{:.3},\"step\":\"wheel\",\"n\":{n},\"hz\":{hz}}}",
                    ms(Instant::now())
                );
            }
            "click-burst" => {
                let (n, dx, dy): (u32, f64, f64) = (
                    num(&mut args, "N"),
                    num(&mut args, "DX"),
                    num(&mut args, "DY"),
                );
                pointer.button(stamp(), BTN_LEFT, wl_pointer::ButtonState::Pressed);
                pointer.frame();
                for _ in 0..n {
                    pointer.motion(stamp(), dx, dy);
                    pointer.frame();
                }
                pointer.button(stamp(), BTN_LEFT, wl_pointer::ButtonState::Released);
                pointer.frame();
                flush(&conn);
                println!(
                    "{{\"ms\":{:.3},\"step\":\"click-burst\",\"n\":{n},\"d\":[{dx},{dy}]}}",
                    ms(Instant::now())
                );
            }
            "wait" => {
                let t: u64 = num(&mut args, "MS");
                std::thread::sleep(Duration::from_millis(t));
            }
            other => {
                eprintln!("virtual-pointer: unknown step {other}");
                std::process::exit(2);
            }
        }
    }
    pointer.destroy();
    flush(&conn);
    let _ = queue.roundtrip(&mut d);
}
