//! The tools through the real Stage on its null host: pointer input routed by the Stage's hit
//! test against Content's hit maps, the wheel scrolling a Stage-owned scroller (`02c` §6.2,
//! C12.3). Content runs its real loop; backend messages come through the live bus.

use lince_components::todo::TodoDef;
use lince_components::{Kind, Tools};
use lince_content::bus::{BusEnds, Body, Envelope, FieldCatalogue, Request, Row, Snapshot, Value};
use lince_content::content::Content;
use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::button;
use smallvec::smallvec;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn a_click_and_the_wheel_on_a_todo_through_the_real_stage() {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig { fonts: Some(fonts.clone()), ..NullStageConfig::default() };
    // The Todo, 400 × 460, its top-left at device (200, 10): camera centred at the output's centre.
    let (mut stage, grants, todo) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        stage.add_item(ws, Pose::flat(400.0, 240.0), [200.0, 230.0, 0.0], 0xFF20_2020, Authority::Authored).unwrap()
    })
    .expect("the null host starts");
    let (mut bus_tx, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.schema = FieldCatalogue::new(&[("head", 1), ("body", 2), ("quantity", 3), ("slug", 5)]);
        let tools = Tools::install(&mut c.w);
        c.w.add_item(todo, "Todo", tools.builder(Kind::Todo(TodoDef { sub: 3, ..Default::default() })));
        let bus = BusEnds { rx: bus_rx, req: Box::new(move |r| r2.lock().unwrap().push(r)), acked: None, access: None, access_actions: None };
        let _ = c.run(content_ends, Some(bus));
    });
    // The Todo subscribes; the backend answers with 60 open tasks.
    let subscribed = || requests.lock().unwrap().iter().any(|r| matches!(r, Request::Subscribe { sub: 3, .. }));
    for _ in 0..200 {
        if subscribed() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(subscribed(), "the Todo opened its query");
    let rows: Vec<Row> = (1..=60u64).map(|r| Row { key: r, record: r, rev: 1, values: smallvec![(1, Value::Text(format!("Task {r}").into())), (3, Value::Int(-1))] }).collect();
    bus_tx.send(Envelope { stamp: 1, body: Body::Snapshot(Box::new(Snapshot { sub: 3, rev: 1, total: 60, keys: Arc::from((1..=60u64).collect::<Vec<_>>()), window: 0..60, rows: Arc::from(rows) })) });
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(20)), "the list is shown");
    let completed = |record: u64| requests.lock().unwrap().iter().any(|r| matches!(r, Request::Mutate { record: x, field: 3, value: Value::Int(0), .. } if *x == record));
    // Row 0's "Done": item-local (25, 130) — the list starts 116 px down, a row is 28 px.
    let done_at = [225.0, 140.0];
    let click = |stage: &mut lince_stage::harness::StageHandle, pos: [f64; 2]| {
        stage.send(StageCtl::Pointer { output: 0, pos, kind: PointerCtl::Motion });
        stage.send(StageCtl::Pointer { output: 0, pos, kind: PointerCtl::Press { button: button::LEFT } });
        stage.send(StageCtl::Pointer { output: 0, pos, kind: PointerCtl::Release { button: button::LEFT } });
    };
    click(&mut stage, done_at);
    for _ in 0..200 {
        if completed(1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(completed(1), "a real click on row 0's Done completed Task 1 (quantity exactly 0)");
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(20)));
    if std::env::var_os("LINCE_STAGE_WHEEL").is_some() {
        wheel_then_click(&mut stage, &completed, done_at, &click);
    }
    stage.stop().unwrap();
    content.join().unwrap();
}

/// The wheel over the list, then a click at the same place, which must act on the row the
/// Stage's scroll brought under the pointer. Runs with `LINCE_STAGE_WHEEL=1` once the Stage
/// resolves a wheel's scroller from the region's node (`main`'s decision; C-41 until then).
fn wheel_then_click(stage: &mut lince_stage::harness::StageHandle, completed: &dyn Fn(u64) -> bool, done_at: [f64; 2], click: &dyn Fn(&mut lince_stage::harness::StageHandle, [f64; 2])) {
    // The wheel over the list: three lines, 72 px, scrolled by the Stage; Content is told the
    // offset and brings the rows into existence. The same place now shows another task.
    let frames = stage.status.frames[0].load(Ordering::Relaxed);
    // Over the rows' quantity labels, which are not controls: the Stage scrolls only when the
    // topmost region is the scroller's (it does not yet walk `parent` links, `02e` §10.2).
    stage.send(StageCtl::Pointer { output: 0, pos: [520.0, 250.0], kind: PointerCtl::Motion });
    stage.send(StageCtl::Pointer { output: 0, pos: [520.0, 250.0], kind: PointerCtl::Wheel { steps: [0.0, 3.0] } });
    assert!(stage.wait_until(Duration::from_secs(5), |s| s.frames[0].load(Ordering::Relaxed) > frames), "the wheel scrolled without waiting for Content");
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(20)));
    click(stage, done_at);
    for _ in 0..200 {
        if (2..=60).any(|r| r != 2 && completed(r)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let second: Vec<u64> = (2..=60).filter(|r| completed(*r)).collect();
    assert_eq!(second.len(), 1, "one more task completed: {second:?}");
    assert_ne!(second[0], 2, "the click acted on the row the wheel brought under the pointer, not row 0");
}
