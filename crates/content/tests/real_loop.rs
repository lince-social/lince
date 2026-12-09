//! Content's real loop over the wire rings, with no Stage behind them: what Content sends always
//! arrives, even when the other side fell behind and nothing else wakes Content (C-118).

use lince_content::harness::headless_content;
use lince_content::style::{LayoutStyle, TextStyle, rgba};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Lod, UiEvent};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

/// 120 component timers a millisecond apart each change a label while nobody takes the transactions:
/// the ring (64) fills and the rest wait on Content's side. Once the last timer has run Content has
/// nothing to wait for, yet when the ring is emptied, without another event sent to Content, what
/// waited goes out.
#[test]
fn transactions_left_on_a_full_ring_go_out_without_another_wake() {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (mut stage, ends, _dynamics) = lince_wire::channels().unwrap();
    let fonts = Arc::new(db);
    let content = std::thread::spawn(move || {
        let (mut c, _block) = headless_content(fonts).unwrap();
        c.w.add_item(
            1,
            "Ticker",
            Rc::new(|w: &mut World, _, root| {
                let ink = TextStyle {
                    face: 0,
                    size: 14.0,
                    line_height: 1.3,
                    colour: rgba(20, 22, 28, 255),
                };
                let n = w.label(root, LayoutStyle::default(), ink, "Tick 0");
                for k in 1..=120u64 {
                    w.after(k * 1_000_000, move |w| {
                        w.set_text(n, Arc::from(format!("Tick {k}")))
                    });
                }
            }),
        );
        let _ = c.run(ends, None);
    });
    stage.ui_tx.send(UiEvent::Configure {
        item: 1,
        size_serial: 1,
        size: [300.0, 60.0],
        px_per_logical: 1.0,
    });
    stage.ui_tx.send(UiEvent::Demand {
        item: 1,
        level: Lod::Live,
        scale: 1.0,
        moving: false,
    });
    std::thread::sleep(Duration::from_millis(600));
    // The ring holds TXN_RING transactions: all of them are there. Only those are taken here, as
    // Content may refill the ring while it is being emptied (that refill is what this test asks
    // for), so draining it until empty counted more than the ring held.
    for taken in 0..lince_wire::links::TXN_RING {
        assert!(
            stage.txn_rx.recv().is_some(),
            "the ring was full: {taken} transactions"
        );
    }
    let mut got = lince_wire::links::TXN_RING;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(500) {
        while stage.txn_rx.recv().is_some() {
            got += 1;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        got > lince_wire::links::TXN_RING,
        "what waited went out: {got} transactions"
    );
    stage.ui_tx.send(UiEvent::Stop);
    content.join().expect("content's thread");
}
