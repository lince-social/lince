//! A Wayland program that measures how a compositor paces it: frame callbacks drive a 60 Hz
//! animation, every commit asks for presentation feedback, and at the end it prints one JSON line
//! with the intervals between presented frames, the refreshes it missed, the frames discarded and
//! the commit-to-presented latency. The same binary runs under Niri and inside lince-interface, so the
//! two can be compared at the protocol level (HANDOFF §7, the programs' harness).
//!
//! ```text
//! pacing-probe [--seconds S] [--size WxH] [--label NAME] [--frames FILE.csv]
//! ```
//!
//! `--size` keeps that size whatever the compositor configures (the same work everywhere);
//! `--frames` writes every frame's callback, commit and presentation times and vblank counter.
//!
//! Shared memory, triple-buffered; each frame rewrites and damages one 64-px band, so the program's
//! own CPU stays small and what is measured is the compositor's path.

use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const BUFFERS: usize = 3;

struct Frame {
    /// CLOCK_MONOTONIC of the frame callback that let this frame be drawn, and of its commit, ns.
    callback: u64,
    committed: u64,
    presented: Option<(u64, u64, u32)>,
    discarded: bool,
}

#[derive(Default)]
struct Probe {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm: Option<xdg_wm_base::XdgWmBase>,
    presentation: Option<wp_presentation::WpPresentation>,
    clock: Option<u32>,
    configured: Option<(u32, i32, i32)>,
    closed: bool,
    frame_due: bool,
    /// When the last frame callback arrived (CLOCK_MONOTONIC ns).
    callback_at: u64,
    busy: [bool; BUFFERS],
    frames: Vec<Frame>,
    refresh_ns: u32,
}

fn monotonic_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

impl Dispatch<wl_registry::WlRegistry, ()> for Probe {
    fn event(
        p: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => p.compositor = Some(reg.bind(name, version.min(4), qh, ())),
                "wl_shm" => p.shm = Some(reg.bind(name, 1, qh, ())),
                "xdg_wm_base" => p.wm = Some(reg.bind(name, 1, qh, ())),
                "wp_presentation" => p.presentation = Some(reg.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Probe {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Probe {
    fn event(
        p: &mut Self,
        _: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            let (w, h) = p.configured.map(|(_, w, h)| (w, h)).unwrap_or((0, 0));
            p.configured = Some((serial, w, h));
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Probe {
    fn event(
        p: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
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

impl Dispatch<wl_callback::WlCallback, ()> for Probe {
    fn event(
        p: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            p.frame_due = true;
            p.callback_at = monotonic_ns();
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, usize> for Probe {
    fn event(
        p: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            p.busy[*i] = false;
        }
    }
}

impl Dispatch<wp_presentation::WpPresentation, ()> for Probe {
    fn event(
        p: &mut Self,
        _: &wp_presentation::WpPresentation,
        event: wp_presentation::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            p.clock = Some(clk_id);
        }
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, usize> for Probe {
    fn event(
        p: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(f) = p.frames.get_mut(*i) else {
            return;
        };
        match event {
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                seq_hi,
                seq_lo,
                flags,
            } => {
                let secs = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                let flags = match flags {
                    WEnum::Value(k) => k.bits(),
                    WEnum::Unknown(b) => b,
                };
                f.presented = Some((
                    secs * 1_000_000_000 + u64::from(tv_nsec),
                    (u64::from(seq_hi) << 32) | u64::from(seq_lo),
                    flags,
                ));
                if refresh > 0 {
                    p.refresh_ns = refresh;
                }
            }
            wp_presentation_feedback::Event::Discarded => f.discarded = true,
            _ => {}
        }
    }
}

delegate_noop!(Probe: ignore wl_compositor::WlCompositor);
delegate_noop!(Probe: ignore wl_shm::WlShm);
delegate_noop!(Probe: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Probe: ignore wl_surface::WlSurface);

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    let mut seconds = 10.0f64;
    let (mut w, mut h) = (640i32, 360i32);
    let mut label = String::from("probe");
    let mut frames_out: Option<String> = None;
    let mut fixed = false;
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
            "--label" => label = args.next().unwrap_or(label),
            "--frames" => frames_out = args.next(),
            _ => {}
        }
    }
    let conn = Connection::connect_to_env().expect("WAYLAND_DISPLAY");
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut p = Probe::default();
    queue.roundtrip(&mut p).expect("registry");
    queue.roundtrip(&mut p).expect("globals");
    let (Some(compositor), Some(shm), Some(wm), Some(presentation)) = (
        p.compositor.clone(),
        p.shm.clone(),
        p.wm.clone(),
        p.presentation.clone(),
    ) else {
        eprintln!(
            "pacing-probe: wl_compositor, wl_shm, xdg_wm_base and wp_presentation are needed"
        );
        std::process::exit(2);
    };
    if p.clock.is_some_and(|c| c != 1) {
        eprintln!("pacing-probe: the presentation clock is not CLOCK_MONOTONIC");
    }
    let surface = compositor.create_surface(&qh, ());
    let xdg = wm.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_title(format!("pacing-probe {label}"));
    toplevel.set_app_id("pacing-probe".into());
    surface.commit();
    while p.configured.is_none() {
        queue.blocking_dispatch(&mut p).expect("configure");
    }
    let (serial, cw, ch) = p.configured.unwrap_or((0, 0, 0));
    if cw > 0 && ch > 0 && !fixed {
        (w, h) = (cw, ch);
    }
    xdg.ack_configure(serial);
    let stride = w * 4;
    let size = (stride * h) as usize;
    let fd =
        rustix::fs::memfd_create("pacing-probe", rustix::fs::MemfdFlags::CLOEXEC).expect("memfd");
    rustix::fs::ftruncate(&fd, (size * BUFFERS) as u64).expect("pool size");
    let file = std::fs::File::from(fd);
    let pool = shm.create_pool(file.as_fd(), (size * BUFFERS) as i32, &qh, ());
    let buffers: Vec<wl_buffer::WlBuffer> = (0..BUFFERS)
        .map(|i| {
            pool.create_buffer(
                (i * size) as i32,
                w,
                h,
                stride,
                wl_shm::Format::Xrgb8888,
                &qh,
                i,
            )
        })
        .collect();
    let gray = vec![0x30u8; size];
    for i in 0..BUFFERS {
        std::os::unix::fs::FileExt::write_all_at(&file, &gray, (i * size) as u64).expect("fill");
    }
    let band = 64.min(h);
    let mut row = vec![0u8; (stride * band) as usize];
    let started = Instant::now();
    let mut n = 0usize;
    p.frame_due = true;
    let mut skipped_busy = 0u32;
    while started.elapsed() < Duration::from_secs_f64(seconds) && !p.closed {
        if p.frame_due {
            let Some(b) = (0..BUFFERS)
                .map(|k| (n + k) % BUFFERS)
                .find(|&k| !p.busy[k])
            else {
                skipped_busy += 1;
                queue.blocking_dispatch(&mut p).expect("dispatch");
                continue;
            };
            p.frame_due = false;
            let y = (n as i32 * 8) % (h - band + 1).max(1);
            row.fill((n % 200) as u8 + 40);
            std::os::unix::fs::FileExt::write_all_at(
                &file,
                &row,
                (b * size + (y * stride) as usize) as u64,
            )
            .expect("draw");
            surface.attach(Some(&buffers[b]), 0, 0);
            surface.damage_buffer(0, y, w, band);
            surface.frame(&qh, ());
            presentation.feedback(&surface, &qh, p.frames.len());
            p.busy[b] = true;
            p.frames.push(Frame {
                callback: p.callback_at,
                committed: monotonic_ns(),
                presented: None,
                discarded: false,
            });
            surface.commit();
            n += 1;
        }
        conn.flush().expect("flush");
        queue.blocking_dispatch(&mut p).expect("dispatch");
    }
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end
        && p.frames
            .iter()
            .rev()
            .take(3)
            .any(|f| f.presented.is_none() && !f.discarded)
    {
        let _ = queue.roundtrip(&mut p);
    }
    if let Some(path) = &frames_out {
        let mut csv = String::from("callback_ns,committed_ns,presented_ns,seq,discarded\n");
        for f in &p.frames {
            let (t, seq) = f.presented.map_or((0, 0), |(t, s, _)| (t, s));
            csv.push_str(&format!(
                "{},{},{},{},{}\n",
                f.callback,
                f.committed,
                t,
                seq,
                u8::from(f.discarded)
            ));
        }
        if let Err(e) = std::fs::write(path, csv) {
            eprintln!("pacing-probe: {path}: {e}");
        }
    }
    let refresh = if p.refresh_ns > 0 {
        f64::from(p.refresh_ns)
    } else {
        16_666_667.0
    };
    let presented: Vec<(u64, u64, u64, u32)> = p
        .frames
        .iter()
        .filter_map(|f| f.presented.map(|(t, s, fl)| (f.committed, t, s, fl)))
        .collect();
    let mut intervals: Vec<f64> = presented
        .windows(2)
        .map(|w| (w[1].1 as f64 - w[0].1 as f64) / 1e6)
        .collect();
    let missed: u64 = presented
        .windows(2)
        .map(|w| w[1].2.saturating_sub(w[0].2).saturating_sub(1))
        .sum();
    let late = intervals
        .iter()
        .filter(|&&i| i > 1.5 * refresh / 1e6)
        .count();
    let mut latency: Vec<f64> = presented
        .iter()
        .map(|(c, t, ..)| (*t as f64 - *c as f64) / 1e6)
        .collect();
    let discarded = p.frames.iter().filter(|f| f.discarded).count();
    let span = presented
        .last()
        .zip(presented.first())
        .map_or(0.0, |(l, f)| (l.1 - f.1) as f64 / 1e9);
    let fps = if span > 0.0 {
        (presented.len() - 1) as f64 / span
    } else {
        0.0
    };
    let zero_copy = presented.iter().filter(|p| p.3 & 0x8 != 0).count();
    println!(
        "{{\"label\":\"{label}\",\"size\":[{w},{h}],\"seconds\":{seconds},\"committed\":{},\"presented\":{},\"discarded\":{discarded},\"fps\":{fps:.2},\"refresh_ms\":{:.3},\
\"interval_ms\":{{\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}},\"late_intervals\":{late},\"missed_refreshes\":{missed},\
\"latency_ms\":{{\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}},\"zero_copy\":{zero_copy},\"waited_for_buffer\":{skipped_busy}}}",
        p.frames.len(),
        presented.len(),
        refresh / 1e6,
        pct(&mut intervals, 0.5),
        pct(&mut intervals, 0.95),
        pct(&mut intervals, 0.99),
        intervals.last().copied().unwrap_or(f64::NAN),
        pct(&mut latency, 0.5),
        pct(&mut latency, 0.95),
        pct(&mut latency, 0.99),
        latency.last().copied().unwrap_or(f64::NAN),
    );
}
