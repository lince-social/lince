use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

#[derive(Default)]
struct Ledger {
    open: Cell<usize>,
    taken: Cell<usize>,
    returned: Cell<usize>,
}

struct Tap<'a> {
    frames: RefCell<VecDeque<Frame>>,
    ledger: &'a Ledger,
    cancel_on_take: Option<&'a Cancel>,
}

impl CameraTap for Tap<'_> {
    fn take(&self) -> Option<Frame> {
        let frame = self.frames.borrow_mut().pop_front()?;
        self.ledger.taken.set(self.ledger.taken.get() + 1);
        if let Some(cancel) = self.cancel_on_take {
            cancel.cancel();
        }
        Some(frame)
    }

    fn give_back(&self, _: Frame) {
        self.ledger.returned.set(self.ledger.returned.get() + 1);
    }
}

impl Drop for Tap<'_> {
    fn drop(&mut self) {
        self.ledger.open.set(self.ledger.open.get() - 1);
    }
}

// With 30 px focal length and 0.4 m baseline the static 4 m plane has 3 px
// disparity. Shift a horizontal band to a known nearer depth, keeping the
// registration anchors above and below it on the original plane.
fn pair(disparity: u32, cancel_on_right: bool) -> Result<Input, String> {
    let (mut input, _) = tests::fixture(0);
    let devices = [1, 2];
    input.profile.source = Source::RectifiedStereo {
        devices,
        baseline_metres: 0.4,
    };
    input.profile.anchors = vec![[10, 3], [27, 3], [10, 20], [27, 20]];
    input.profile.withheld = vec![([15, 12], 12. / disparity as f32)];
    let cancel = Cancel::new().unwrap();
    let ledger = Ledger::default();
    let result = capture(devices, input.profile.size, &cancel, |id, size| {
        let [w, h] = size;
        let mut rgb = Vec::new();
        for y in 0..h {
            let d = if id == devices[0] {
                0
            } else if (7..=16).contains(&y) {
                disparity
            } else {
                3
            };
            for x in 0..w {
                rgb.extend_from_slice(&[((x + d) * 6) as u8; 3]);
            }
        }
        let frame = |at| Frame {
            size,
            rgb: rgb.clone(),
            at,
            error_ns: Ok(0),
            index: at,
        };
        // A stale left frame must be returned before matching the next one
        // exactly on the permitted 20 ms boundary.
        let frames = if !cancel_on_right && id == devices[0] {
            VecDeque::from([frame(9_999_999), frame(50_000_000)])
        } else {
            VecDeque::from([frame(30_000_000)])
        };
        ledger.open.set(ledger.open.get() + 1);
        Ok(Tap {
            frames: RefCell::new(frames),
            ledger: &ledger,
            cancel_on_take: (cancel_on_right && id == devices[1]).then_some(&cancel),
        })
    });
    assert_eq!(ledger.open.get(), 0);
    assert_eq!(ledger.taken.get(), if cancel_on_right { 2 } else { 3 });
    assert_eq!(ledger.returned.get(), ledger.taken.get());
    input.window = result?;
    Ok(input)
}

#[test]
fn rectified_pairs_report_both_timestamps_and_recover_two_depth_changes() {
    for d in [3, 4, 6] {
        let input = pair(d, false).unwrap();
        let answer = geometry(&serde_json::to_vec(&input).unwrap(), &[]).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&answer).unwrap();
        let r = &v["extras"]["report"];
        assert_eq!(v["extras"]["capturedNs"], 50_000_000);
        assert_eq!(r["stereoCaptureNs"], json!([50_000_000, 30_000_000]));
        assert_eq!(r["stereoSkewNs"], 20_000_000);
        assert_eq!(r["newBricks"].as_u64().unwrap() == 0, d == 3);
        assert!(r["withheldErrorsMetres"][0].as_f64().unwrap().abs() < 0.05);
    }
}

#[test]
fn worker_refuses_excess_skew_and_misaligned_rig() {
    let mut input = pair(3, false).unwrap();
    let reject = |input: &Input| geometry(&serde_json::to_vec(input).unwrap(), &[]).unwrap_err();
    input.profile.source = Source::RectifiedStereo {
        devices: [1, 2],
        baseline_metres: 0.5,
    };
    assert!(reject(&input).contains("Misaligned window"));
    input.profile.source = Source::RectifiedStereo {
        devices: [1, 2],
        baseline_metres: 0.4,
    };
    if let Capture::Stereo { at, .. } = &mut input.window {
        at[0] += 1;
    }
    assert!(reject(&input).contains("20 ms"));
}

#[test]
fn cancelling_collection_releases_both_taps_and_returns_pending_frames() {
    assert!(matches!(pair(3, true), Err(e) if e == "Stereo capture cancelled"));
    let cancel = Cancel::new().unwrap();
    cancel.cancel();
    let stopped = capture::<Frames>([1, 2], [32, 24], &cancel, |_, _| panic!("opened a camera"));
    assert!(matches!(stopped, Err(e) if e == "Stereo capture cancelled"));
}
