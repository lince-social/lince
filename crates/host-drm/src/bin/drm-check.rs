//! The owner's check of the display-plane host on a free virtual terminal (`crates/host-drm`,
//! B5; `TRY-ON-A-TTY.md`). It runs the host without the Stage: the seat through libseat, every
//! connected output set to its mode, a frame per vblank painted on the CPU into linear buffers
//! (a moving bar, redrawn by buffer age with damage clips), the pointer on the cursor plane,
//! input, virtual-terminal switching and hot-plug. It reports each output's flip intervals.
//!
//! Keys while it runs: Escape (or Ctrl+Alt+Backspace) ends it; Ctrl+Alt+F1…F12 switch terminals.
//! It ends by itself after `--seconds` (default 60). Everything is logged to `--log` (the
//! terminal it runs on is hidden behind the displays).
//!
//! It must not run inside a desktop session: libseat refuses there, and nothing is touched.

use lince_host_drm::host::next_vblank_of;
use lince_host_drm::{DrmConfig, DrmHost, DumbScanout, open_session};
use lince_stage::host::{Host, HostEvent, PresentInfo};
use lince_stage::scene::damage::Region;
use lince_stage::time::{Ns, now_ns};
use rustix::event::epoll;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

const KEY_ESC: u32 = 1;
const BAR: i32 = 48;
const STEP: i32 = 6;

/// One output's frames and their timing.
#[derive(Default)]
struct Out {
    serial: u64,
    frames: u64,
    pending: bool,
    /// Bar positions of the last frames, newest first (for redraw by age).
    bars: Vec<i32>,
    last_flip: Option<Ns>,
    intervals: Vec<u64>,
    discarded: u64,
}

struct Log(Option<std::fs::File>);

impl Log {
    fn line(&mut self, s: &str) {
        if let Some(f) = &mut self.0 {
            let _ = writeln!(f, "{s}");
        }
        eprintln!("{s}");
    }
}

fn fill(bytes: &mut [u8], pitch: u32, rect: [i32; 4], colour: u32) {
    let px = colour.to_ne_bytes();
    for y in rect[1].max(0)..rect[3] {
        let row = (y as u32 * pitch) as usize;
        for x in rect[0].max(0)..rect[2] {
            let at = row + x as usize * 4;
            if let Some(d) = bytes.get_mut(at..at + 4) {
                d.copy_from_slice(&px);
            }
        }
    }
}

/// Paints frame `n` of an output into a buffer of `age` (0: everything), returning the damage.
fn paint(bytes: &mut [u8], pitch: u32, w: u32, h: u32, age: u8, bars: &[i32], key_colour: u32) -> Vec<[i32; 4]> {
    let (w, h) = (w as i32, h as i32);
    let x = bars[0];
    let mut damage = Vec::new();
    if age == 0 || age as usize > bars.len() {
        fill(bytes, pitch, [0, 0, w, h], 0x0020_2428);
        // Colour blocks: red, green, blue, white. Wrong colours mean a wrong format.
        for (i, c) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0x00ff_ffff].iter().enumerate() {
            fill(bytes, pitch, [16 + 72 * i as i32, 16, 80 + 72 * i as i32, 80], *c);
        }
        damage.push([0, 0, w, h]);
    } else {
        // Clear the bars this buffer still shows, from the frames it missed.
        for &old in bars.iter().take(age as usize + 1).skip(1) {
            fill(bytes, pitch, [old, 96, old + BAR, h], 0x0020_2428);
            damage.push([old, 96, old + BAR, h]);
        }
    }
    fill(bytes, pitch, [x, 96, x + BAR, h], 0x00e0_e0e0);
    damage.push([x, 96, x + BAR, h]);
    // The key indicator: its colour changes with every key press.
    fill(bytes, pitch, [w - 80, 16, w - 16, 80], key_colour);
    damage.push([w - 80, 16, w - 16, 80]);
    damage
}

fn percentile(v: &[u64], p: f64) -> u64 {
    if v.is_empty() {
        return 0;
    }
    let mut s = v.to_vec();
    s.sort_unstable();
    s[((s.len() - 1) as f64 * p).round() as usize]
}

fn main() -> ExitCode {
    let mut seconds = 60u64;
    let mut log_path: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seconds" => seconds = args.next().and_then(|s| s.parse().ok()).unwrap_or(60).clamp(5, 3600),
            "--log" => log_path = args.next().map(PathBuf::from),
            "-h" | "--help" => {
                println!("drm-check [--seconds N] [--log FILE]: the display-plane host on a free virtual terminal (Escape ends it)");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("drm-check: unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let mut log = Log(log_path.as_ref().and_then(|p| std::fs::File::create(p).ok()));
    if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some() {
        log.line("drm-check: a desktop session is running here (WAYLAND_DISPLAY or DISPLAY is set); run it on a free virtual terminal instead");
        return ExitCode::from(2);
    }
    let cfg = match DrmConfig::from_env() {
        Ok(c) => c,
        Err(e) => {
            log.line(&format!("drm-check: configuration: {e}"));
            return ExitCode::from(2);
        }
    };
    let parts = match open_session(&cfg) {
        Ok(p) => p,
        Err(e) => {
            log.line(&format!("drm-check: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let mut host = match DrmHost::new(parts, Box::new(DumbScanout::new()), cfg) {
        Ok(h) => h,
        Err(e) => {
            log.line(&format!("drm-check: {e}"));
            return ExitCode::FAILURE;
        }
    };
    log.line(&format!("drm-check: {}", host.describe()));
    let ep = match epoll::create(epoll::CreateFlags::CLOEXEC) {
        Ok(e) => e,
        Err(e) => {
            log.line(&format!("drm-check: epoll: {e}"));
            return ExitCode::FAILURE;
        }
    };
    for fd in host.sources() {
        let _ = epoll::add(&ep, fd, epoll::EventData::new_u64(0), epoll::EventFlags::IN);
    }
    let n = host.outputs().len();
    let mut outs: Vec<Out> = (0..n).map(|_| Out::default()).collect();
    let start = now_ns();
    let end = start + seconds * 1_000_000_000;
    let mut next_report = start + 1_000_000_000;
    let mut key_colour = 0x0040_4040u32;
    let (mut keys, mut pointer_events) = (0u64, 0u64);
    let mut events = Vec::new();
    let mut ready = [epoll::Event { flags: epoll::EventFlags::empty(), data: epoll::EventData::new_u64(0) }; 8];
    let mut quit = false;
    while !quit && now_ns() < end {
        let _ = epoll::wait(&ep, &mut ready[..], Some(&rustix::time::Timespec { tv_sec: 0, tv_nsec: 100_000_000 }));
        let now = now_ns();
        events.clear();
        host.poll(now, &mut events);
        for ev in &events {
            match *ev {
                HostEvent::Flip { output, ts, .. } => {
                    let o = &mut outs[output];
                    o.pending = false;
                    if let Some(prev) = o.last_flip {
                        o.intervals.push(ts.saturating_sub(prev));
                    }
                    o.last_flip = Some(ts);
                }
                HostEvent::Discarded { output, .. } => {
                    outs[output].pending = false;
                    outs[output].discarded += 1;
                    outs[output].last_flip = None;
                }
                HostEvent::Presentable { output, presentable } => {
                    log.line(&format!("drm-check: output {output} {}", if presentable { "is shown again; redrawing everything" } else { "cannot present (paused, unplugged or in a mode set)" }));
                    outs[output].bars.clear();
                    outs[output].last_flip = None;
                    outs[output].pending = false;
                }
                HostEvent::OutputChanged { output } => {
                    let d = host.outputs().get(output).map(|d| format!("{} {}x{}, period {} ns", d.name, d.width, d.height, d.period_ns)).unwrap_or_default();
                    log.line(&format!("drm-check: output {output} changed: {d}"));
                }
                HostEvent::Session { active } => log.line(&format!("drm-check: the session is {}", if active { "back" } else { "away" })),
                HostEvent::Lid { closed } => log.line(&format!("drm-check: lid {}", if closed { "closed" } else { "opened" })),
                HostEvent::Touch { output, id, phase, pos, .. } => log.line(&format!("drm-check: touch {id} {phase:?} on output {output} at {:.0},{:.0}", pos[0], pos[1])),
                HostEvent::Tablet { output, tool, tip, pos, pressure, .. } => {
                    if tip.is_some() {
                        log.line(&format!("drm-check: tablet tool {tool} tip {tip:?} on output {output} at {:.0},{:.0}, pressure {pressure:.2}", pos[0], pos[1]));
                    }
                }
                HostEvent::Key { code, pressed, .. } => {
                    keys += 1;
                    if pressed {
                        key_colour = key_colour.rotate_left(5) ^ (code.wrapping_mul(0x9e37_79b9) & 0x00ff_ffff);
                    }
                    if code == KEY_ESC && pressed {
                        log.line("drm-check: Escape: ending");
                        quit = true;
                    }
                }
                HostEvent::Pointer { output, pos, kind, .. } => {
                    pointer_events += 1;
                    if pointer_events.is_multiple_of(200) || !matches!(kind, lince_stage::stage::PointerCtl::Relative { .. }) {
                        log.line(&format!("drm-check: pointer {kind:?} on output {output} at {:.0},{:.0}", pos[0], pos[1]));
                    }
                }
                HostEvent::Close => {
                    log.line("drm-check: Ctrl+Alt+Backspace: ending");
                    quit = true;
                }
                _ => {}
            }
        }
        // A frame for every output that has none in flight: one per vblank.
        for (o, out) in outs.iter_mut().enumerate() {
            if out.pending || !host.presentable(o) {
                continue;
            }
            let Some(t) = host.acquire(o) else {
                continue;
            };
            let age = t.image.age;
            let w = t.image.width as i32;
            let x = out.bars.first().map_or(0, |b| (b + STEP) % (w - BAR).max(1));
            out.bars.insert(0, x);
            out.bars.truncate(8);
            let Some((bytes, pitch, pw, ph)) = host.acquired_pixels(o) else {
                continue;
            };
            let damage_rects = paint(bytes, pitch, pw, ph, age, &out.bars, key_colour);
            let mut region = Region::default();
            let bounds = lince_stage::geom::IRect { x0: 0, y0: 0, x1: pw as i32, y1: ph as i32 };
            for d in damage_rects {
                region.add(lince_stage::geom::IRect { x0: d[0], y0: d[1], x1: d[2], y1: d[3] }, 0, bounds);
            }
            out.serial += 1;
            out.frames += 1;
            out.pending = true;
            let target_vblank = next_vblank_of(&host, o, now).unwrap_or(now);
            host.present(o, PresentInfo { serial: out.serial, target_vblank, target: t.image, present_wait: None }, &region, lince_stage::host::CursorUpdate::Unchanged);
        }
        if now >= next_report {
            next_report += 1_000_000_000;
            let mut line = format!("drm-check: {:>3} s, keys {keys}, pointer events {pointer_events}", (now - start) / 1_000_000_000);
            for (i, o) in outs.iter().enumerate() {
                let last: Vec<u64> = o.intervals.iter().rev().take(120).copied().collect();
                line.push_str(&format!(" | out {i}: {} frames, interval p50 {:.3} ms p99 {:.3} ms", o.frames, percentile(&last, 0.5) as f64 / 1e6, percentile(&last, 0.99) as f64 / 1e6));
            }
            log.line(&line);
        }
    }
    for (i, o) in outs.iter().enumerate() {
        let period = host.outputs().get(i).map_or(16_666_667, |d| d.period_ns);
        let missed = o.intervals.iter().filter(|&&iv| iv > period + period / 2).count();
        log.line(&format!(
            "drm-check: output {i}: {} frames, {} intervals, p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms, {} longer than 1.5 periods ({:.3} ms), {} discarded",
            o.frames,
            o.intervals.len(),
            percentile(&o.intervals, 0.5) as f64 / 1e6,
            percentile(&o.intervals, 0.99) as f64 / 1e6,
            o.intervals.iter().max().copied().unwrap_or(0) as f64 / 1e6,
            missed,
            period as f64 / 1e6,
            o.discarded
        ));
    }
    log.line(&format!("drm-check: stats {}", host.stats()));
    ExitCode::SUCCESS
}
