//! Native Content press to KMS flip. A scripted press is stamped on receipt, and a
//! nested compositor's flip is its parent's latch. Neither belongs in these samples.

use std::sync::{Arc, OnceLock};

use lince_stage::host::Host;
use lince_stage::input::latency::{InputTrace, TRACES, Traced};
use lince_stage::measure::{FrameRec, InputClass, quantile};
use lince_stage::stage::{Stage, StageReport};
use serde_json::{Value, json};

use super::Phase;

/// The Stage thread takes the snapshot after its loop returns. A control message sent
/// after logout could race disconnection. A timed request could miss the final flip.
#[derive(Clone, Default)]
pub(in crate::window) struct PressTraces(Arc<OnceLock<Traced>>);

impl PressTraces {
    pub(in crate::window) fn capture<H: Host>(&self, stage: &Stage<H>) {
        self.0.get_or_init(|| stage.input_latency());
    }

    pub(in crate::window) fn record(
        &self,
        report: &StageReport,
        phases: &[Phase],
        physical: bool,
    ) -> Value {
        if !physical {
            return Value::Null;
        }
        let Some(traces) = self.0.get() else {
            return json!({ "captured": false });
        };
        let buttons = report.host["input"]["buttons"].as_u64();
        let uninterrupted = report.host["host"]["pauses"].as_u64() == Some(0)
            && report.host["host"]["hotplugs"].as_u64() == Some(0);
        let phases: Vec<_> = phases
            .iter()
            .filter(|p| matches!(p.name, "hold" | "session" | "workflow"))
            .map(|p| {
                let outputs: Vec<_> = report
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(o, desc)| {
                        let mut data = presses(
                            traces,
                            p,
                            o,
                            report.frames.get(o).map_or(&[], Vec::as_slice),
                            report.frame_totals.get(o).copied(),
                            uninterrupted
                                && !desc.reports_presentation
                                && buttons.is_some_and(|n| n > 0),
                        );
                        data["name"] = json!(desc.name);
                        data
                    })
                    .collect();
                json!({ "phase": p.name, "start_ns": p.start, "end_ns": p.end, "outputs": outputs })
            })
            .collect();
        // The host counts button events (including releases) over the entire run. The
        // trace counts only presses routed to native Content during the named interval.
        json!({
            "captured": true,
            "host_button_events": buttons,
            "uninterrupted": uninterrupted,
            "phases": phases,
        })
    }
}

fn in_phase(press: &InputTrace, p: &Phase, output: usize) -> bool {
    if press.class != InputClass::Button || press.stage_only || usize::from(press.output) != output
    {
        return false;
    }
    // Keep malformed device timestamps in the count if Stage received the press in
    // this phase. Silently omitting such a sample would let an incomplete run pass.
    let t = if press.t_dev == 0 || press.t_dev > press.t_stage {
        press.t_stage
    } else {
        press.t_dev
    };
    (p.start..p.end).contains(&t)
}

fn shown(press: &InputTrace, frame: &FrameRec) -> bool {
    // Stage also advances the frame clock on discard. A KMS page flip both latches
    // and presents the frame, whereas a discarded frame has no presentation time.
    frame.output == press.output
        // An unrelated overlay or direct scan-out can carry the acknowledged
        // input sequence without redrawing the native content.
        && frame.n.passes > 0
        && frame.covers_input >= press.seq
        && press.t_dev > 0
        && press.t_dev <= press.t_stage
        && press.t_stage <= press.t_routed
        && press.t_routed <= press.t_answered
        && press.t_answered <= frame.t_submitted
        && frame.t_submitted <= frame.t_flip
        && frame.t_flip == frame.t_presented
}

fn presses(
    traces: &Traced,
    p: &Phase,
    output: usize,
    frames: &[FrameRec],
    total: Option<u64>,
    eligible: bool,
) -> Value {
    // Both rings overwrite their oldest entries. An earlier phase can wrap without
    // invalidating this one, provided the retained records reach back before its start.
    let inputs_covered = traces.len() < TRACES || traces[0].0.t_stage < p.start;
    let frames_covered = total.is_some_and(|n| {
        n == frames.len() as u64
            || (n > frames.len() as u64 && frames.first().is_some_and(|f| f.t_latch < p.start))
    });
    let mut times = Vec::new();
    let mut samples = Vec::new();
    for (press, split) in traces {
        if !in_phase(press, p, output) {
            continue;
        }
        let frame = split.as_ref().and_then(|s| {
            let i = frames.binary_search_by_key(&s.frame, |f| f.serial).ok()?;
            Some(&frames[i])
        });
        let flip = frame.filter(|f| shown(press, f)).map(|f| f.t_flip);
        if let Some(ts) = flip {
            times.push(ts - press.t_dev);
        }
        samples.push(json!({
            "seq": press.seq, "t_dev": press.t_dev, "t_stage": press.t_stage,
            "t_routed": press.t_routed, "t_answered": press.t_answered,
            "frame": frame.map(|f| f.serial), "t_flip": flip,
        }));
    }
    let complete = eligible
        && inputs_covered
        && frames_covered
        && !times.is_empty()
        && times.len() == samples.len();
    json!({
        "output": output,
        "eligible": eligible,
        "input_history_complete": inputs_covered,
        "frame_history_complete": frames_covered,
        "presses_traced": samples.len(),
        "presses_shown": times.len(),
        "press_to_flip_p95_ns": complete.then(|| quantile(&mut times, 0.95)),
        "samples": samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOLD: Phase = Phase {
        name: "hold",
        start: 100,
        end: 10_000_000_000,
    };

    fn sample(seq: u64, t: u64, ns: u64) -> (InputTrace, FrameRec) {
        let press = InputTrace {
            class: InputClass::Button,
            output: 1,
            seq,
            stage_only: false,
            t_dev: t,
            t_stage: t + 1,
            t_routed: t + 2,
            t_answered: t + 3,
        };
        let frame = FrameRec {
            serial: 10 + seq,
            output: 1,
            covers_input: seq,
            t_latch: t + 4,
            t_submitted: t + 5,
            t_flip: t + ns,
            t_presented: t + ns,
            n: lince_stage::measure::FrameCounts {
                passes: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        (press, frame)
    }

    #[test]
    fn an_overlay_only_flip_does_not_show_a_native_press() {
        let (press, mut frame) = sample(1, HOLD.start, 100);
        frame.n.passes = 0;
        let inputs = vec![(press, press.split(&[frame]))];
        let record = presses(&inputs, &HOLD, 1, &[frame], Some(1), true);
        assert_eq!(record["presses_traced"], 1);
        assert_eq!(record["presses_shown"], 0);
        assert!(record["press_to_flip_p95_ns"].is_null());
    }

    #[test]
    fn only_native_presses_on_the_measured_output_in_the_half_open_phase_count() {
        let (p, f) = sample(1, HOLD.start, 33_000_001);
        let mut traces = vec![(p, p.split(&[f]))];
        traces.push((InputTrace { output: 0, ..p }, None));
        traces.push((
            InputTrace {
                class: InputClass::Key,
                ..p
            },
            None,
        ));
        traces.push((
            InputTrace {
                stage_only: true,
                ..p
            },
            None,
        ));
        traces.push((sample(2, HOLD.end, 40).0, None));
        let record = presses(&traces, &HOLD, 1, &[f], Some(1), true);
        assert_eq!(record["presses_traced"], 1);
        assert_eq!(record["presses_shown"], 1);
        assert_eq!(record["press_to_flip_p95_ns"], 33_000_001);
        assert_eq!(record["samples"][0]["t_flip"], f.t_flip);
        assert!(presses(&traces, &HOLD, 1, &[f], Some(1), false)["press_to_flip_p95_ns"].is_null());
    }

    #[test]
    fn the_nearest_rank_requires_every_press_to_have_a_real_flip() {
        let (mut inputs, mut frames): (Vec<_>, Vec<_>) = (1..=20)
            .map(|n| sample(n, n * 100_000_000, 33_000_000 + n))
            .unzip();
        let record = |inputs: &[InputTrace], frames: &[FrameRec]| {
            let traces = inputs.iter().map(|p| (*p, p.split(frames))).collect();
            presses(&traces, &HOLD, 1, frames, Some(frames.len() as u64), true)
        };
        assert_eq!(record(&inputs, &frames)["press_to_flip_p95_ns"], 33_000_019);
        assert!(record(&[], &frames)["press_to_flip_p95_ns"].is_null());
        assert!(record(&inputs, &frames[..19])["press_to_flip_p95_ns"].is_null());
        frames[0].t_presented = 0;
        inputs[1].t_dev = 0;
        inputs[2].t_answered = 0;
        frames[3].output = 0;
        let result = record(&inputs, &frames);
        assert_eq!(result["presses_traced"], 20);
        assert_eq!(result["presses_shown"], 16);
        assert!(result["press_to_flip_p95_ns"].is_null());
    }

    #[test]
    fn a_wrapped_ring_must_still_cover_the_whole_phase() {
        let (p, f) = sample(1, 150, 20);
        let mut motion = p;
        motion.class = InputClass::Motion;
        let mut traces = vec![(motion, None); TRACES];
        traces[TRACES - 1] = (p, p.split(&[f]));
        let record = |traces: &Traced, frames: &[FrameRec], count| {
            presses(traces, &HOLD, 1, frames, Some(count), true)
        };
        assert!(record(&traces, &[f], 1)["press_to_flip_p95_ns"].is_null());
        traces[0].0.t_stage = HOLD.start - 1;
        assert!(record(&traces, &[f], 2)["press_to_flip_p95_ns"].is_null());
        let earlier = sample(0, 30, 40).1;
        assert_eq!(
            record(&traces, &[earlier, f], 3)["press_to_flip_p95_ns"],
            20
        );
    }

    #[test]
    fn missing_capture_and_interrupted_or_scripted_sessions_never_supply_a_percentile() {
        let (p, f) = sample(1, HOLD.start, 40);
        let display = |name: &str| lince_stage::host::OutputDesc {
            name: name.into(),
            width: 1920,
            height: 1080,
            period_ns: 16_666_667,
            scale: 1.,
            phase: None,
            present_latency_ns: 0,
            needs_present_wait: false,
            reports_presentation: false,
            shows_at_once_when_idle: false,
        };
        let mut report = StageReport {
            outputs: vec![display("eDP"), display("HDMI")],
            frames: vec![vec![], vec![f]],
            frame_totals: vec![0, 1],
            populations: vec![],
            inputs: vec![],
            counters: Default::default(),
            text: Default::default(),
            wakes_sent_to_stage: 0,
            host: json!({"host": {"pauses": 0, "hotplugs": 0}, "input": {"buttons": 2}}),
            overruns: vec![],
            queue_priority: String::new(),
        };
        let traces = PressTraces::default();
        let phases = [Phase {
            name: "session",
            ..HOLD
        }];
        assert_eq!(traces.record(&report, &phases, true)["captured"], false);
        traces.0.set(vec![(p, p.split(&[f]))]).unwrap();
        assert!(traces.record(&report, &phases, false).is_null());
        let record = traces.record(&report, &phases, true);
        let outputs = &record["phases"][0]["outputs"];
        assert!(outputs[0]["press_to_flip_p95_ns"].is_null());
        assert_eq!(outputs[1]["name"], "HDMI");
        assert_eq!(outputs[1]["press_to_flip_p95_ns"], 40);
        for key in ["pauses", "hotplugs"] {
            report.host["host"][key] = json!(1);
            let record = traces.record(&report, &phases, true);
            assert!(record["phases"][0]["outputs"][1]["press_to_flip_p95_ns"].is_null());
            report.host["host"][key] = json!(0);
        }
    }
}
