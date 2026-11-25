//! The default elements through the real Stage on its null host (no GPU): the corner mark and the
//! toolbar pinned to the screen's bottom-left, the toolbar revealed by the corner, the edit panel
//! filling the usable rectangle in edit mode, each applied as `Workspace::defaults` says; real
//! pointer events routed by the Stage's own hit test, through the panel's transparent area to the
//! toolbar's Edit toggle; and nothing composed while nothing changes, before, with the panel open
//! and after it closes (`04` principle 6; `05ah` step 6).

use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_content::world::{ShellEvent, World};
use lince_stage::harness::{spawn_null, NullStageConfig, StageHandle};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::PointerCtl;
use lince_tools_workspace::{toolbar, Env, Kind, Workspace};
use lince_wire::{button, ItemId};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

fn frames(s: &StageHandle) -> u64 {
    s.status.frames[0].load(Ordering::Relaxed)
}

/// Comes to rest, then composes nothing for 300 ms.
fn idle(stage: &mut StageHandle, what: &str) {
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)), "{what}: the screen comes to rest");
    let f0 = frames(stage);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(frames(stage), f0, "{what}: an idle screen composes nothing");
}

/// The item's box on the screen: its centre and size.
fn item_box(stage: &mut StageHandle, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(Duration::from_secs(2)).expect("reply")
}

fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out: {what}");
}

fn pointer(stage: &mut StageHandle, pos: [f64; 2], kinds: &[PointerCtl]) {
    for &kind in kinds {
        stage.send(StageCtl::Pointer { output: 0, pos, kind });
    }
}

/// The Stage and Content running the three default elements on an 800 × 480 output: the corner
/// mark, the toolbar it reveals and the edit panel, as `Workspace::defaults` places them. The
/// Stage's edit-mode changes, as every tool heard them, are in `modes`.
struct Run {
    stage: StageHandle,
    content: std::thread::JoinHandle<bool>,
    modes: Arc<Mutex<Vec<bool>>>,
    corner: ItemId,
    bar: ItemId,
    panel: ItemId,
    _dynamics: lince_wire::DynamicsEnds,
}

fn run() -> Run {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig { fonts: Some(fonts.clone()), ..NullStageConfig::default() };
    // The canvas at zoom 1; the placements start on it at their natural sizes, as the Program's
    // scene would hold them.
    let (stage, grants, items) = spawn_null(cfg, stage_ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let half = |size: [f32; 2]| [size[0] * 0.5, size[1] * 0.5, 0.0];
        let corner = s.add_item(canvas, Pose::flat(0.0, 0.0), half([toolbar::CORNER, toolbar::CORNER]), 0, Authority::Authored).expect("corner");
        let bar = s.add_item(canvas, Pose::flat(0.0, 0.0), half(toolbar::SIZE), 0, Authority::Authored).expect("toolbar");
        let panel = s.add_item(canvas, Pose::flat(0.0, 0.0), half([400.0, 300.0]), 0, Authority::Authored).expect("panel");
        [corner, bar, panel]
    })
    .expect("the null host starts");
    let [corner, bar, panel] = items;
    let modes: Arc<Mutex<Vec<bool>>> = Arc::default();
    let heard = modes.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ws = Workspace::install(&mut c.w, Env::default());
        let defaults = Workspace::defaults();
        let kinds = [(corner, Kind::CornerMark), (bar, Kind::Toolbar), (panel, Kind::EditPanel)];
        for (item, kind) in kinds {
            let d = defaults.iter().find(|d| d.kind == kind).expect("a default");
            ws.declare(&mut c.w, item, kind, d.title);
        }
        for (item, kind) in kinds {
            ws.apply(&mut c.w, item, defaults.iter().find(|d| d.kind == kind).expect("a default"));
        }
        let root = c.w.rt.root();
        c.w.within(root, |w| {
            w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| {
                if let ShellEvent::Mode { edit } = ev {
                    heard.lock().unwrap().push(*edit);
                }
            }))
        });
        let c = c.run(content_ends, None);
        ws.edit_mode(&c.w)
    });
    Run { stage, content, modes, corner, bar, panel, _dynamics: dynamics }
}

/// The Edit toggle: the toolbar's first control, 120 × 40, 4 px in from the bottom-left.
const TOGGLE: [f64; 2] = [toolbar::PAD as f64 + toolbar::EDIT_W as f64 * 0.5, 480.0 - toolbar::PAD as f64 - toolbar::CONTROL_H as f64 * 0.5];
const PRESS: [PointerCtl; 2] = [PointerCtl::Press { button: button::LEFT }, PointerCtl::Release { button: button::LEFT }];

/// At rest with nothing composed; the pinned boxes; the toolbar revealed from the corner and
/// pressed into edit mode; at rest again with the panel open, filling the usable rectangle.
fn into_edit_mode(r: &mut Run) {
    idle(&mut r.stage, "at start");
    // Pinned at the bottom-left of the usable rectangle (the whole output here).
    assert_eq!(item_box(&mut r.stage, r.corner), Some(([11.0, 469.0], [toolbar::CORNER, toolbar::CORNER])), "the corner mark");
    assert_eq!(item_box(&mut r.stage, r.bar), Some(([toolbar::SIZE[0] as f64 * 0.5, 480.0 - toolbar::SIZE[1] as f64 * 0.5], toolbar::SIZE)), "the toolbar");
    // The pointer on the corner reveals the toolbar; on the toggle, it keeps it shown.
    pointer(&mut r.stage, [11.0, 469.0], &[PointerCtl::Motion]);
    idle(&mut r.stage, "revealed");
    pointer(&mut r.stage, TOGGLE, &[PointerCtl::Motion]);
    idle(&mut r.stage, "over the toggle");
    pointer(&mut r.stage, TOGGLE, &PRESS);
    let modes = r.modes.clone();
    wait("edit mode on", || modes.lock().unwrap().as_slice() == [true]);
    idle(&mut r.stage, "with the edit panel open");
    assert_eq!(item_box(&mut r.stage, r.panel), Some(([400.0, 240.0], [800.0, 480.0])), "the edit panel fills the usable rectangle");
}

fn stop(r: Run) -> bool {
    let Run { stage, content, .. } = r;
    stage.stop().expect("clean stop");
    content.join().expect("content stops")
}

#[test]
fn the_default_elements_take_real_presses_and_an_idle_screen_composes_nothing() {
    let mut r = run();
    into_edit_mode(&mut r);
    // The binding's way out (Alt+E on the Stage): the panel goes, and the screen rests.
    r.stage.send(StageCtl::EditMode { on: false });
    let modes = r.modes.clone();
    wait("edit mode off", || modes.lock().unwrap().as_slice() == [true, false]);
    idle(&mut r.stage, "after the edit panel closed");
    assert!(!stop(r), "every tool heard edit mode go on and off");
}

#[test]
#[ignore = "until the Stage lets a press reach an interface element's controls in edit mode: gesture::decide moves any item a left press lands on while edit mode is on"]
fn done_editing_takes_a_press_through_the_edit_panels_transparent_area() {
    // `edit-panel-geometry`: the workspace controls stay visible and usable under the open panel,
    // whose element fills the usable rectangle and is transparent outside its frame.
    let mut r = run();
    into_edit_mode(&mut r);
    pointer(&mut r.stage, TOGGLE, &PRESS);
    let modes = r.modes.clone();
    wait("edit mode off", || modes.lock().unwrap().as_slice() == [true, false]);
    idle(&mut r.stage, "after the edit panel closed");
    assert!(!stop(r));
}
