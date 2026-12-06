use super::*;

use std::f64::consts::TAU;

use lince_dynamics::articulation::{
    Articulation, CONTROLLER, LinkPort, MECHANISM_MAP, link_port, mechanism_chain, mechanism_rig,
};
use lince_wire::TICK_NS;

fn mechanism() -> Articulation {
    Articulation::new(
        "mechanism",
        mechanism_chain(),
        &mechanism_rig(),
        &MECHANISM_MAP,
    )
    .expect("the mechanism maps")
}

/// A fresh scratch folder for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lince-capture-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn plan() -> Plan {
    Plan {
        selection: "mechanism: upper, lower".into(),
        source: "test swing".into(),
        stride: 30,
        observe: vec![link_port(0, LinkPort::Angle), link_port(1, LinkPort::Angle)],
        observe_stride: 2,
        bodies: 2,
        max_bytes: 4 * 1024 * 1024,
        max_duration: 10 * lince_wire::stepping::SECOND,
    }
}

/// `steps` steps of a one-hertz swing, its targets sent through the capture before each step;
/// the motors take over at step `switch_at`.
fn drive(cap: &mut Capture, a: &mut Articulation, steps: u32, switch_at: Option<u32>) {
    for step in 0..steps {
        if switch_at == Some(step) {
            cap.input(a, CONTROLLER, Value::Int(1))
                .expect("the controller is an input");
        }
        let next = a.now() + TICK_NS;
        let (s, c) = (TAU * next as f64 * 1e-9).sin_cos();
        let q = [
            (-80.0 + 20.0 * s).to_radians(),
            (60.0 + 10.0 * s).to_radians(),
        ];
        let r = [(20.0 * TAU * c).to_radians(), (10.0 * TAU * c).to_radians()];
        for (k, (q, r)) in q.iter().zip(&r).enumerate() {
            cap.input(a, link_port(k, LinkPort::Target), Value::Real(*q))
                .expect("a target");
            cap.input(a, link_port(k, LinkPort::TargetRate), Value::Real(*r))
                .expect("a rate");
        }
        cap.advance(a, next).expect("the capture advances");
    }
}

/// The completion checks' second box: replay the recorded commands from the first snapshot and
/// reach the recorded final hash.
#[test]
fn a_short_capture_replays_to_its_final_hash() {
    let dir = scratch("complete");
    let mut a = mechanism();
    let mut cap = Capture::start(&dir, plan(), &a).expect("the capture starts");
    assert!(cap.estimate(lince_wire::stepping::SECOND) > 0);
    drive(&mut cap, &mut a, 120, Some(48));
    assert!(cap.bytes() > 0);
    let recording = cap.stop(&a).expect("the capture stops");
    assert_eq!(recording.status, Status::Complete);
    assert_eq!(recording.end, Some(120 * TICK_NS));
    assert_eq!(recording.final_hash, Some(a.state_hash()));
    assert_eq!(recording.commands.len(), 120 * 4 + 1);
    assert_eq!(
        recording.checkpoints.len(),
        5,
        "at steps 0, 30, 60, 90 and 120"
    );
    assert!(recording.missing.is_empty());
    assert_eq!(recording.coverage(), (0, 120 * TICK_NS));

    let mut copy = mechanism();
    assert_eq!(
        recording
            .replay(&mut copy)
            .expect("the replay reaches the end"),
        a.state_hash()
    );
    let mut copy = mechanism();
    assert_eq!(
        recording.verify(&mut copy).expect("every snapshot holds"),
        4
    );

    let lines = recording.lines();
    assert!(
        lines[0].starts_with("Recording Complete · 0.000–1.000 s"),
        "{}",
        lines[0]
    );
    assert!(lines.iter().any(|l| l.contains("seek bound 30 steps")));
    assert!(
        lines
            .iter()
            .any(|l| l.contains("scrubbing only, never replayed"))
    );
    let port = link_port(0, LinkPort::Angle);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with(&format!("Observed port {port} · 60 samples"))),
        "{lines:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The completion checks' first box: interrupt a capture and reopen the partial artifact.
#[test]
fn an_interrupted_capture_reopens_as_a_partial_recording() {
    let dir = scratch("interrupted");
    let mut a = mechanism();
    let mut cap = Capture::start(&dir, plan(), &a).expect("the capture starts");
    drive(&mut cap, &mut a, 72, Some(10));
    drop(cap);
    let recording = Recording::open(&dir).expect("the partial recording opens");
    assert_eq!(recording.status, Status::Interrupted);
    assert_eq!(recording.end, None);
    assert_eq!(recording.final_hash, None);
    assert_eq!(recording.checkpoints.len(), 3, "at steps 0, 30 and 60");
    assert_eq!(recording.coverage(), (0, 60 * TICK_NS));
    assert!(recording.lines()[0].starts_with("Recording Interrupted (partial)"));
    let last = recording.checkpoints.last().map(|c| c.hash);
    let mut copy = mechanism();
    assert_eq!(recording.replay(&mut copy).ok(), last);

    // A chunk lost after the first: the recording reads up to it.
    let lost = recording.chunks[1].hash.clone();
    fs::write(dir.join(CHUNKS).join(&lost), b"not the chunk").expect("scratch write");
    let damaged = Recording::open(&dir).expect("still opens");
    assert_eq!(damaged.missing.first(), Some(&lost));
    assert_eq!(damaged.checkpoints.len(), 1);
    assert_eq!(damaged.coverage(), (0, 0));
    assert!(damaged.lines().iter().any(|l| l.starts_with("Missing")));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_budget_stops_the_capture_and_the_rest_still_replays() {
    let dir = scratch("time-budget");
    let mut a = mechanism();
    let mut short = plan();
    short.max_duration = lince_wire::stepping::SECOND / 4;
    let mut cap = Capture::start(&dir, short, &a).expect("the capture starts");
    drive(&mut cap, &mut a, 60, None);
    assert!(!cap.recording());
    let recording = cap.stop(&a).expect("stops");
    assert_eq!(recording.status, Status::Truncated("time budget".into()));
    let end = recording.end.expect("an end");
    assert!((31 * TICK_NS..=32 * TICK_NS).contains(&end), "{end}");
    let mut copy = mechanism();
    assert_eq!(recording.replay(&mut copy).ok(), recording.final_hash);
    let _ = fs::remove_dir_all(&dir);

    let dir = scratch("byte-budget");
    let mut a = mechanism();
    let mut small = plan();
    small.max_bytes = 5_000;
    let mut cap = Capture::start(&dir, small, &a).expect("the capture starts");
    drive(&mut cap, &mut a, 60, None);
    let recording = cap.stop(&a).expect("stops");
    assert_eq!(recording.status, Status::Truncated("byte budget".into()));
    let mut copy = mechanism();
    assert_eq!(recording.replay(&mut copy).ok(), recording.final_hash);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_plan_records_only_what_it_names() {
    let dir = scratch("plans");
    let a = mechanism();
    let mut bad = plan();
    bad.stride = 0;
    assert!(matches!(
        Capture::start(&dir, bad, &a),
        Err(CaptureError::Plan(_))
    ));
    let mut bad = plan();
    bad.observe = vec![link_port(0, LinkPort::Target)];
    assert!(matches!(
        Capture::start(&dir, bad, &a),
        Err(CaptureError::Plan(_))
    ));
    let cap = Capture::start(&dir, plan(), &a).expect("starts");
    drop(cap);
    assert!(matches!(
        Capture::start(&dir, plan(), &a),
        Err(CaptureError::Exists)
    ));
    let _ = fs::remove_dir_all(&dir);
}
