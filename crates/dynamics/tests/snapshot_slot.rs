//! The two properties of `lince_wire`'s snapshot slot the physics thread relies on (DECISIONS.md
//! D-04): neither side ever waits, and with merging nothing that moved is lost — the settled
//! snapshot is never overwritten while unread.

use lince_wire::{Pose, PoseSnapshot, Row, Vel, merge_unread, snapshot_slot};

fn entry(row: Row, x: f64) -> (Row, Pose, Vel) {
    (row, Pose::flat(x, 0.0), Vel::default())
}

#[test]
fn a_settled_snapshot_waits_for_a_reader_that_comes_late() {
    let (mut p, mut r) = snapshot_slot();
    let mut s: Box<PoseSnapshot> = p.buffer();
    s.settled = true;
    s.tick = 9;
    p.publish(s);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let got = r.take().unwrap();
    assert!(got.settled && got.tick == 9);
}

#[test]
fn two_threads_never_wait_and_no_row_is_lost() {
    let (mut p, mut r) = snapshot_slot();
    let writer = std::thread::spawn(move || {
        let mut scratch = Vec::new();
        for tick in 0..20_000u64 {
            let mut s = p.buffer();
            s.tick = tick;
            s.poses.push(entry(tick as Row, tick as f64));
            if let Some(u) = p.reclaim_unread() {
                merge_unread(&mut s.poses, &u.poses, |_| true, &mut scratch);
                p.recycle(u);
            }
            p.publish(s);
        }
    });
    let mut last = 0;
    let mut seen = std::collections::BTreeSet::new();
    while last != 19_999 {
        if let Some(s) = r.take() {
            assert!(s.tick >= last, "ticks never go back");
            last = s.tick;
            seen.extend(s.poses.iter().map(|e| e.0));
            r.give_back(s);
        }
        std::hint::spin_loop();
    }
    writer.join().unwrap();
    assert_eq!(seen.len(), 20_000, "every row published was seen");
}
