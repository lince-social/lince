//! Waiting for a rig's Stage: brought up, settled, its late pipelines made, its frames shown.
//! Shared by the proof's scenarios and the tests that drive a rig.

use super::{Rig, check_stage};
use crate::stage::StageStatus;
use crate::stage::proto::StageCtl;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub(crate) fn sleep(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
}

pub(crate) fn all_idle(s: &StageStatus, outputs: usize) -> bool {
    (0..outputs).all(|o| s.idle[o].load(Ordering::Relaxed))
}

/// Waits until every item in view has its summary, every glyph its raster, and every output is
/// idle and stays idle for 400 ms (the settle frames of C6.4 come 150 ms after the last change).
pub fn bring_up(rig: &Rig) -> Result<f64, String> {
    let t0 = std::time::Instant::now();
    let outputs = rig.info.outputs.len();
    let trace = std::env::var_os("LINCE_PROOF_TRACE_BRING_UP").map(|_| {
        let (status, stop) = (
            rig.status.clone(),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        let stop2 = stop.clone();
        let join = std::thread::spawn(move || {
            let mut last = String::new();
            while !stop2.load(Ordering::Relaxed) {
                let s = &status;
                let now = format!(
                    "frames {} prepared {} landed {} summaries {}/{} quiet {} idle {}",
                    (0..outputs)
                        .map(|o| s.frames[o].load(Ordering::Relaxed))
                        .sum::<u64>(),
                    s.images_prepared.load(Ordering::Relaxed),
                    s.images_landed.load(Ordering::Relaxed),
                    s.summaries.load(Ordering::Relaxed),
                    s.demanded.load(Ordering::Relaxed),
                    s.text_quiet.load(Ordering::Relaxed),
                    all_idle(s, outputs)
                );
                if now != last {
                    eprintln!(
                        "bring-up {:8.1} ms: {now}",
                        t0.elapsed().as_secs_f64() * 1e3
                    );
                    last = now;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        (stop, join)
    });
    let result = bring_up_inner(rig, t0, outputs);
    if let Some((stop, join)) = trace {
        stop.store(true, Ordering::Relaxed);
        let _ = join.join();
        eprintln!("bring-up done {:8.1} ms", t0.elapsed().as_secs_f64() * 1e3);
    }
    result
}

fn bring_up_inner(rig: &Rig, t0: std::time::Instant, outputs: usize) -> Result<f64, String> {
    let empty = rig.info.items == 0 && rig.info.idle_items == 0;
    let arrived = |s: &StageStatus| {
        let demanded = s.demanded.load(Ordering::Relaxed);
        let nothing_asked =
            demanded == 0 && t0.elapsed() > Duration::from_secs(1) && all_idle(s, outputs);
        (demanded > 0 || empty || nothing_asked)
            && s.summaries.load(Ordering::Relaxed) >= demanded
            && s.text_quiet.load(Ordering::Relaxed)
    };
    if !rig.wait_until(Duration::from_secs(60), arrived) {
        check_stage(&rig.status)?;
        return Err(format!(
            "content did not arrive: {} summaries for {} demanded",
            rig.status.summaries.load(Ordering::Relaxed),
            rig.status.demanded.load(Ordering::Relaxed)
        ));
    }
    if rig.wait_until(Duration::from_secs(20), |s| all_idle(s, outputs)) {
        BRING_UP_SHOWN_NS.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }
    settle(rig, outputs)?;
    Ok(t0.elapsed().as_secs_f64() * 1e3)
}

/// When the last bring-up first showed everything it asked for (`bring_up_inner`), ns from its start.
pub(crate) static BRING_UP_SHOWN_NS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Waits until the late Prep step has made every pipeline (DR-24), so a measurement sees the
/// pipelines of the steady state (the specialised ones of DR-30 included). Nothing to wait for
/// with no GPU.
pub fn wait_pipelines(rig: &Rig) {
    if rig.info.host_name == "null" {
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    while crate::gpu::cache::STARTUP.late_ns.load(Ordering::Relaxed) == 0
        && !rig.status.fatal.load(Ordering::Relaxed)
        && std::time::Instant::now() < deadline
    {
        sleep(0.01);
    }
}

/// Waits until the host shows what it is given: three redraws of the busy output in a row
/// reach the screen within a quarter of a second each. A window that the host compositor is
/// not showing yet fails this until it is shown; measuring before that would measure the
/// window manager.
pub fn wait_shown(rig: &mut Rig) -> Result<(), String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let outputs = rig.info.outputs.len();
    let mut good = 0;
    while good < 3 {
        check_stage(&rig.status)?;
        if std::time::Instant::now() > deadline {
            return Err(
                "the host does not show the busy output's frames (is its window visible?)".into(),
            );
        }
        let before = rig.status.shown[0].load(Ordering::Relaxed);
        rig.send(StageCtl::Redraw { output: 0 });
        good = if rig.wait_until(Duration::from_millis(250), |s| {
            s.shown[0].load(Ordering::Relaxed) > before
        }) {
            good + 1
        } else {
            0
        };
    }
    settle(rig, outputs)
}

/// Waits for every output to be idle, with no frame for 400 ms.
pub fn settle(rig: &Rig, outputs: usize) -> Result<(), String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if !rig.wait_until(Duration::from_secs(20), |s| {
            all_idle(s, outputs) && s.text_quiet.load(Ordering::Relaxed)
        }) {
            check_stage(&rig.status)?;
            let s = &rig.status;
            let per: Vec<String> = (0..outputs)
                .map(|o| {
                    format!(
                        "output {o}: frames {} flips {} idle {}",
                        s.frames[o].load(Ordering::Relaxed),
                        s.flips[o].load(Ordering::Relaxed),
                        s.idle[o].load(Ordering::Relaxed)
                    )
                })
                .collect();
            return Err(format!(
                "outputs did not become idle ({}; skipped {}, text quiet {}, submissions {})",
                per.join("; "),
                s.skipped.load(Ordering::Relaxed),
                s.text_quiet.load(Ordering::Relaxed),
                s.submissions.load(Ordering::Relaxed)
            ));
        }
        let frames: u64 = (0..outputs)
            .map(|o| rig.status.frames[o].load(Ordering::Relaxed))
            .sum();
        sleep(0.4);
        let after: u64 = (0..outputs)
            .map(|o| rig.status.frames[o].load(Ordering::Relaxed))
            .sum();
        if after == frames && all_idle(&rig.status, outputs) {
            return Ok(());
        }
        if std::time::Instant::now() > deadline {
            return Err("outputs kept producing frames".into());
        }
    }
}
