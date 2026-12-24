//! Presentation evidence for a scripted workspace interval on an off-screen output.
//! The press starts at Stage receipt. Physical-device latency has its own KMS trace.
use lince_stage::input::latency::TRACES;
use lince_stage::measure::InputClass;
use lince_stage::stage::proto::FrameEvidence;
use serde_json::{Value, json};

use crate::driver::trials::{median, rank95};

/// Keep the cost of drawing the observed room separate from solving the
/// same circuit. A null output or missing timestamp query gives no GPU cost.
pub(crate) fn render(interval: &Value, trace: &FrameEvidence, painted: bool) -> Value {
    let window = interval["t0_ns"].as_u64().unwrap_or(0)..interval["t1_ns"].as_u64().unwrap_or(0);
    let mut cpu = Vec::new();
    let mut gpu = Vec::new();
    for f in trace
        .frames
        .iter()
        .filter(|f| window.contains(&f.t_presented))
    {
        cpu.push(f.cpu_ns);
        gpu.push(f.gpu_total_ns);
    }
    let callbacks =
        interval["on_time"].as_u64().unwrap_or(0) + interval["late"].as_u64().unwrap_or(0);
    let complete = painted
        && callbacks > 0
        && callbacks == cpu.len() as u64
        && interval["unknown"] == 0
        && !cpu.contains(&0);
    json!({
        "complete": complete, "stage_cpu_ns": cpu,
        "gpu_complete": complete && !gpu.contains(&0), "gpu_ns": gpu,
    })
}

pub(crate) fn report(interval: &Value, trace: &FrameEvidence, painted: bool) -> Value {
    let start = interval["t0_ns"].as_u64().unwrap_or(0);
    let end = interval["t1_ns"].as_u64().unwrap_or(0);
    let window = start..end;
    let on_time = interval["on_time"].as_u64().unwrap_or(0);
    let late = interval["late"].as_u64().unwrap_or(0);
    let known = on_time + late;
    let mut gaps = Vec::new();
    if !painted {
        gaps.push("no painted output");
    }
    let hz = 1e9 / trace.period_ns as f64;
    if (hz - 60.).abs() > 0.01 {
        gaps.push("the output did not run at 60 Hz");
    }
    if trace.traces.len() == TRACES && trace.traces[0].0.t_stage >= start {
        gaps.push("the input trace no longer covers the interval");
    }
    if trace.composed > trace.frames.len() as u64
        && trace
            .frames
            .first()
            .is_none_or(|frame| frame.t_latch >= start)
    {
        gaps.push("the frame trace no longer covers the interval");
    }
    let frames: Vec<_> = trace
        .frames
        .iter()
        .filter(|f| window.contains(&f.t_presented))
        .collect();
    // The press lookup below needs an ordered trace and a unique frame per serial.
    if trace.frames.windows(2).any(|pair| pair[0].serial >= pair[1].serial) {
        gaps.push("duplicate or unordered frame serials");
    }
    if known == 0
        || interval["unknown"] != 0
        || known != frames.len() as u64
        || late != frames.iter().filter(|f| f.late).count() as u64
    {
        gaps.push("the callback counts do not match complete presentation records");
    }
    // Headless flips at its target or at a later virtual vblank, only
    // after the fence signalled. A GPU duration alone cannot establish this.
    if painted && frames.iter().any(|f| {
        f.t_gpu_done == 0 || f.t_gpu_done < f.t_submitted || f.t_gpu_done > f.t_presented
            || f.t_latch > f.t_inputs || f.t_inputs > f.t_built || f.t_built > f.t_submitted
            // Submission is timestamped after queuing. GPU work can
            // overlap that call, but cannot predate this frame's latch.
            || u64::from(f.gpu_total_ns) > f.t_gpu_done.saturating_sub(f.t_latch)
            || f.target_vblank == 0 || f.target_vblank > f.t_presented
            || f.late != (f.t_presented - f.target_vblank > trace.period_ns / 2)
    }) {
        gaps.push("inconsistent GPU completion, presentation or deadline");
    }
    let cpu: Vec<_> = frames.iter().map(|f| f.cpu_ns as f64 / 1e6).collect();
    if cpu.contains(&0.) {
        gaps.push("a frame lacks a Stage CPU sample");
    }
    let mut samples = Vec::new();
    let mut ms = Vec::new();
    let mut sequences = std::collections::BTreeSet::new();
    for (press, split) in &trace.traces {
        if press.class != InputClass::Button
            || press.stage_only
            || press.output != 0
            || !window.contains(&press.t_stage)
        {
            continue;
        }
        sequences.insert(press.seq);
        let frame = split.and_then(|s| {
            let i = trace
                .frames
                .binary_search_by_key(&s.frame, |f| f.serial)
                .ok()?;
            Some(&trace.frames[i])
        });
        let shown = frame.filter(|f| {
            press.t_stage <= press.t_routed
                && press.t_routed <= press.t_answered
                // The Stage drains its last replies during composition. All inputs
                // must be covered before the scene is sampled for this frame.
                && press.t_answered <= f.t_inputs
                && f.t_latch <= f.t_inputs
                && f.t_inputs <= f.t_built
                && f.t_built <= f.t_submitted
                && f.t_submitted <= f.t_presented
                && f.covers_input >= press.seq
                && window.contains(&f.t_presented)
        });
        let latency = shown.map(|f| (f.t_presented - press.t_stage) as f64 / 1e6);
        ms.extend(latency);
        samples.push(json!({
            "seq": press.seq, "received_ns": press.t_stage, "routed_ns": press.t_routed,
            "answered_ns": press.t_answered, "serial": frame.map(|f| f.serial),
            "latch_ns": frame.map(|f| f.t_latch),
            "inputs_ns": frame.map(|f| f.t_inputs),
            "built_ns": frame.map(|f| f.t_built),
            "covers_input": frame.map(|f| f.covers_input),
            "target_ns": frame.map(|f| f.target_vblank),
            "submitted_ns": frame.map(|f| f.t_submitted),
            "gpu_done_ns": shown.and_then(|f| (f.t_gpu_done != 0).then_some(f.t_gpu_done)),
            "presented_ns": shown.map(|f| f.t_presented), "ms": latency,
        }));
    }
    if samples.is_empty()
        || samples.len() != ms.len()
        || sequences.len() != samples.len()
        || interval["presses"].as_u64() != Some(samples.len() as u64)
    {
        gaps.push("a scripted press lacks its matching presented frame");
    }
    let share = (known > 0).then(|| on_time as f64 / known as f64);
    let p50 = median(&cpu);
    let p95 = rank95(&ms);
    let complete = gaps.is_empty();
    let passes = complete
        && share.is_some_and(|x| x >= 0.99)
        && p50.is_some_and(|x| x <= 1.)
        && p95.is_some_and(|x| x <= 33.)
        && !trace.continuous;
    json!({
        "source": "scripted Stage press to presentation",
        "refresh_hz": hz, "on_time_fraction": share,
        "stage_cpu_ms": cpu, "stage_cpu_p50_ms": p50,
        "serials": frames.iter().map(|f| f.serial).collect::<Vec<_>>(),
        // Keep the evidence from the Stage ring after the interval. A callback
        // count alone cannot distinguish a late latch from a missed GPU fence.
        "misses": frames.iter().filter(|f| f.late).collect::<Vec<_>>(),
        "presses": samples, "press_p95_ms": p95,
        "continuous_at_rest": trace.continuous, "complete": complete,
        "open": gaps, "passed": passes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_stage::input::latency::InputTrace;
    use lince_stage::measure::FrameRec;

    #[test]
    fn each_press_needs_the_frame_that_answered_it_and_every_callback_must_be_known() {
        let press = InputTrace {
            seq: 17,
            class: InputClass::Button,
            stage_only: false,
            output: 0,
            t_dev: 90,
            t_stage: 100,
            t_routed: 101,
            t_answered: 200,
        };
        let frame = FrameRec {
            serial: 8,
            covers_input: 17,
            t_latch: 201,
            t_inputs: 201,
            t_built: 202,
            t_submitted: 202,
            t_gpu_done: 203,
            target_vblank: 33_000_100,
            cpu_ns: 1_000_000,
            t_flip: 33_000_100,
            t_presented: 33_000_100,
            ..FrameRec::default()
        };
        let mut trace = FrameEvidence {
            period_ns: 16_666_667,
            composed: 1,
            continuous: false,
            frames: vec![frame],
            traces: vec![(press, press.split(&[frame]))],
        };
        let mut interval = json!({
            "t0_ns": 100, "t1_ns": 33_000_101, "on_time": 1,
            "late": 0, "unknown": 0, "presses": 1,
        });
        let at_limits = report(&interval, &trace, true);
        assert_eq!(at_limits["press_p95_ms"], 33.);
        assert_eq!(at_limits["passed"], true, "{at_limits}");
        trace.frames[0].gpu_total_ns = 3;
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        trace.frames[0] = frame;
        for time in [0, 201, 33_000_101] {
            trace.frames[0].t_gpu_done = time;
            assert_eq!(report(&interval, &trace, true)["complete"], false);
        }
        trace.frames[0] = frame;
        trace.traces.push(trace.traces[0]);
        interval["presses"] = json!(2);
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        trace.traces.pop();
        interval["presses"] = json!(1);
        trace.frames.push(frame);
        interval["on_time"] = json!(2);
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        trace.frames.pop();
        interval["on_time"] = json!(1);
        assert_eq!(report(&interval, &trace, false)["complete"], false);
        trace.continuous = true;
        assert_eq!(report(&interval, &trace, true)["passed"], false);
        trace.continuous = false;
        interval["presses"] = json!(2);
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        interval["presses"] = json!(1);
        interval["unknown"] = json!(1);
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        interval["unknown"] = json!(0);
        interval["on_time"] = json!(0);
        interval["late"] = json!(1);
        trace.frames[0].late = true;
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        trace.frames[0].target_vblank -= trace.period_ns;
        trace.frames[0].t_gpu_done = 17_000_000;
        let late = report(&interval, &trace, true);
        assert_eq!(late["complete"], true);
        assert_eq!(late["passed"], false);
        assert_eq!(late["presses"][0]["latch_ns"], 201);
        assert_eq!(late["presses"][0]["submitted_ns"], 202);
        assert_eq!(late["presses"][0]["gpu_done_ns"], 17_000_000);
        assert_eq!(late["misses"][0]["serial"], late["presses"][0]["serial"]);
        assert_eq!(late["misses"][0]["late"], true);
        assert_eq!(at_limits["misses"], json!([]));
        // A turn can reach Stage between the start of composition and
        // the last input drain. A later one cannot belong to this frame.
        trace.frames[0].t_latch = 190;
        let during = report(&interval, &trace, true);
        assert_eq!(during["complete"], true);
        assert_eq!(during["press_p95_ms"], 33.);
        trace.frames[0].t_inputs = 199;
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        trace.frames[0].t_inputs = 203;
        assert_eq!(report(&interval, &trace, true)["complete"], false);
        trace.frames[0].t_inputs = 201;
        trace.frames[0].covers_input -= 1;
        assert_eq!(report(&interval, &trace, true)["complete"], false);
    }
}
