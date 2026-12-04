//! The default elements through the real Stage on its null host (no GPU): the corner mark and the
//! toolbar pinned to the screen's bottom-left, the toolbar revealed by the corner, the edit panel
//! filling the usable rectangle in edit mode, each applied as `Workspace::defaults` says; real
//! pointer events routed by the Stage's own hit test, through the panel's transparent area to the
//! toolbar's Edit toggle; and nothing composed while nothing changes, before, with the panel open
//! and after it closes (`04` principle 6; `05ah` step 6).

use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_content::vocab::Visible;
use lince_content::world::{ShellEvent, World};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{ItemId, button};
use lince_workspace::{Env, Kind, Workspace, toolbar};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The real-Stage tests run one at a time: each asserts that an idle screen composes nothing for
/// 300 ms, which threads of a concurrent test would make depend on the scheduler under load.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn frames(s: &StageHandle) -> u64 {
    s.status.frames[0].load(Ordering::Relaxed)
}

/// Comes to rest, then composes nothing for 300 ms.
fn idle(stage: &mut StageHandle, what: &str) {
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "{what}: the screen comes to rest"
    );
    let f0 = frames(stage);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(frames(stage), f0, "{what}: an idle screen composes nothing");
}

/// Whether `item` is drawn from Content's rows: the Stage holds a hit map of a Content turn that
/// the last flipped frame contained. An idle check waits for it where Content owes an element's
/// rows: the Stage alone cannot tell that Content, starved by load, has yet to answer a demand.
fn drawn(stage: &mut StageHandle, item: ItemId) -> bool {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item, reply: tx });
    rx.recv_timeout(Duration::from_secs(5)).is_ok_and(|p| {
        p.maps
            .first()
            .is_some_and(|(turn, _)| p.flipped_turn.first().is_some_and(|f| f >= turn))
    })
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
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }
}

/// The Stage and Content running the three default elements on an 800 × 480 output: the corner
/// mark, the toolbar it reveals and the edit panel, as `Workspace::defaults` places them. The
/// Stage's edit-mode changes, as every component heard them, are in `modes`.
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
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (stage, grants, items) = spawn_null(cfg, stage_ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let half = |size: [f32; 2]| [size[0] * 0.5, size[1] * 0.5, 0.0];
        let corner = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                half([toolbar::CORNER, toolbar::CORNER]),
                0,
                Authority::Authored,
            )
            .expect("corner");
        let bar = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                half(toolbar::SIZE),
                0,
                Authority::Authored,
            )
            .expect("toolbar");
        let panel = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                half([400.0, 300.0]),
                0,
                Authority::Authored,
            )
            .expect("panel");
        s.set_visible(bar, Visible::Shown(false));
        s.set_visible(panel, Visible::EditMode);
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
        let kinds = [
            (corner, Kind::CornerMark),
            (bar, Kind::Toolbar),
            (panel, Kind::EditPanel),
        ];
        for (item, kind) in kinds {
            let d = defaults.iter().find(|d| d.kind == kind).expect("a default");
            ws.declare(&mut c.w, item, kind, d.title, 0);
        }
        for (item, kind) in kinds {
            ws.apply(
                &mut c.w,
                item,
                defaults.iter().find(|d| d.kind == kind).expect("a default"),
            );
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
    Run {
        stage,
        content,
        modes,
        corner,
        bar,
        panel,
        _dynamics: dynamics,
    }
}

/// The Edit toggle: the toolbar's first control, 120 × 40, 4 px in from the bottom-left.
const TOGGLE: [f64; 2] = [
    toolbar::PAD as f64 + toolbar::EDIT_W as f64 * 0.5,
    480.0 - toolbar::PAD as f64 - toolbar::CONTROL_H as f64 * 0.5,
];
const PRESS: [PointerCtl; 2] = [
    PointerCtl::Press {
        button: button::LEFT,
    },
    PointerCtl::Release {
        button: button::LEFT,
    },
];

/// At rest with nothing composed; the pinned boxes; the toolbar revealed from the corner and
/// pressed into edit mode; at rest again with the panel open, filling the usable rectangle.
fn into_edit_mode(r: &mut Run) {
    wait("the corner mark drawn", || drawn(&mut r.stage, r.corner));
    idle(&mut r.stage, "at start");
    assert_eq!(
        item_box(&mut r.stage, r.corner),
        Some(([11.0, 469.0], [toolbar::CORNER, toolbar::CORNER])),
        "the corner mark"
    );
    assert_eq!(
        item_box(&mut r.stage, r.bar),
        Some((
            [
                toolbar::SIZE[0] as f64 * 0.5,
                480.0 - toolbar::SIZE[1] as f64 * 0.5
            ],
            toolbar::SIZE
        )),
        "the toolbar"
    );
    pointer(&mut r.stage, [11.0, 469.0], &[PointerCtl::Motion]);
    wait("the toolbar drawn", || drawn(&mut r.stage, r.bar));
    idle(&mut r.stage, "revealed");
    pointer(&mut r.stage, TOGGLE, &[PointerCtl::Motion]);
    idle(&mut r.stage, "over the toggle");
    pointer(&mut r.stage, TOGGLE, &PRESS);
    let modes = r.modes.clone();
    wait("edit mode on", || {
        modes.lock().unwrap().as_slice() == [true]
    });
    wait("the edit panel drawn", || drawn(&mut r.stage, r.panel));
    idle(&mut r.stage, "with the edit panel open");
    assert_eq!(
        item_box(&mut r.stage, r.panel),
        Some(([400.0, 240.0], [800.0, 480.0])),
        "the edit panel fills the usable rectangle"
    );
}

fn stop(r: Run) -> bool {
    let Run { stage, content, .. } = r;
    stage.stop().expect("clean stop");
    content.join().expect("content stops")
}

#[test]
fn the_default_elements_take_real_presses_and_an_idle_screen_composes_nothing() {
    let _serial = serial();
    let mut r = run();
    into_edit_mode(&mut r);
    r.stage.send(StageCtl::EditMode { on: false });
    let modes = r.modes.clone();
    wait("edit mode off", || {
        modes.lock().unwrap().as_slice() == [true, false]
    });
    idle(&mut r.stage, "after the edit panel closed");
    assert!(!stop(r), "every component heard edit mode go on and off");
}

/// A hidden element whose rows Content releases composes nothing: 2 s after edit mode ends,
/// Content lets the edit panel's rows go (its release grace), a transaction that touches only the
/// hidden panel. Before the Stage's DR-68 (render, 7962e84e) it composed one frame over the
/// panel's area each time edit mode ended, and the same for any built element that hid (the
/// palette, the dialog, Overview, a popup, the file picker).
#[test]
fn a_hidden_panel_whose_rows_are_released_composes_nothing() {
    let _serial = serial();
    let mut r = run();
    into_edit_mode(&mut r);
    r.stage.send(StageCtl::EditMode { on: false });
    let modes = r.modes.clone();
    wait("edit mode off", || {
        modes.lock().unwrap().as_slice() == [true, false]
    });
    idle(&mut r.stage, "after the edit panel closed");
    let (f0, t0) = (
        frames(&r.stage),
        r.stage.status.txns.load(Ordering::Relaxed),
    );
    let released = r.stage.wait_until(Duration::from_secs(10), |s| {
        s.txns.load(Ordering::Relaxed) > t0
    });
    assert!(released, "Content releases the hidden panel's rows");
    assert!(
        r.stage
            .settle(Duration::from_millis(250), Duration::from_secs(30)),
        "at rest after the release"
    );
    assert_eq!(
        frames(&r.stage),
        f0,
        "the release of a hidden element's rows composes nothing"
    );
    assert!(!stop(r));
}

#[test]
fn done_editing_takes_a_press_through_the_edit_panels_transparent_area() {
    let _serial = serial();
    let mut r = run();
    into_edit_mode(&mut r);
    pointer(&mut r.stage, TOGGLE, &PRESS);
    let modes = r.modes.clone();
    wait("edit mode off", || {
        modes.lock().unwrap().as_slice() == [true, false]
    });
    idle(&mut r.stage, "after the edit panel closed");
    assert!(!stop(r));
}

/// Stage DS-38 on the real Stage: the toolbar's box is its body in edit mode only. A card lies on
/// the canvas under the 6 px gap between the toolbar's Edit toggle and its Focus control. Outside
/// edit mode a press in the gap passes through to the card; in edit mode the same press selects the
/// toolbar and a drag moves it, while its toggle above keeps its own press.
#[test]
fn the_toolbar_is_grabbed_between_its_controls_in_edit_mode_and_passes_presses_through_outside() {
    use lince_controls::look;
    let _serial = serial();
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let gap_x = f64::from(toolbar::PAD + toolbar::EDIT_W) + 3.0;
    let gap = [gap_x, 480.0 - f64::from(toolbar::ROW_H) * 0.5];
    let (mut stage, grants, [bar, card]) = spawn_null(cfg, stage_ends, move |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = s
            .add_item(
                canvas,
                Pose::flat(gap[0] - 400.0, gap[1] - 240.0),
                [40.0, 30.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        let bar = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [toolbar::SIZE[0] * 0.5, toolbar::SIZE[1] * 0.5, 0.0],
                0,
                Authority::Authored,
            )
            .expect("toolbar");
        [bar, card]
    })
    .expect("the null host starts");
    let pressed: Arc<Mutex<u32>> = Arc::default();
    type Heard = Arc<Mutex<(Vec<bool>, Vec<Vec<ItemId>>)>>;
    let heard: Heard = Arc::default();
    let (p, h) = (pressed.clone(), heard.clone());
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ws = Workspace::install(&mut c.w, Env::default());
        let d = Workspace::defaults()
            .into_iter()
            .find(|d| d.kind == Kind::Toolbar)
            .expect("the toolbar's default");
        ws.declare(&mut c.w, bar, Kind::Toolbar, d.title, 0);
        ws.apply(&mut c.w, bar, &d);
        c.w.add_item(
            card,
            "Card",
            Rc::new(move |w: &mut World, _item, root| {
                let p = p.clone();
                look::make_button(w, root, Some("Card".into()), move |_w| {
                    *p.lock().unwrap() += 1
                });
            }),
        );
        c.w.set_immediate(card, true);
        let root = c.w.rt.root();
        c.w.within(root, |w| {
            w.on_shell(Rc::new(move |_: &mut World, ev: &ShellEvent| match ev {
                ShellEvent::Mode { edit } => h.lock().unwrap().0.push(*edit),
                ShellEvent::Selection { items, .. } => h.lock().unwrap().1.push(items.clone()),
                _ => {}
            }))
        });
        c.run(content_ends, None);
    });
    wait("the toolbar and the card drawn", || {
        drawn(&mut stage, bar) && drawn(&mut stage, card)
    });
    idle(&mut stage, "at start");
    let home = item_box(&mut stage, bar).expect("the toolbar's box");
    pointer(&mut stage, gap, &[PointerCtl::Motion]);
    pointer(&mut stage, gap, &PRESS);
    let p = pressed.clone();
    wait("the card pressed through the gap", || {
        *p.lock().unwrap() == 1
    });
    idle(&mut stage, "after the press");
    assert_eq!(item_box(&mut stage, bar), Some(home), "the toolbar stays");
    stage.send(StageCtl::EditMode { on: true });
    let h = heard.clone();
    wait("edit mode on", || h.lock().unwrap().0 == [true]);
    pointer(
        &mut stage,
        gap,
        &[PointerCtl::Press {
            button: button::LEFT,
        }],
    );
    for k in 1..=10 {
        let f = f64::from(k) / 10.0;
        pointer(
            &mut stage,
            [gap[0] + 40.0 * f, gap[1] - 100.0 * f],
            &[PointerCtl::Motion],
        );
    }
    pointer(
        &mut stage,
        [gap[0] + 40.0, gap[1] - 100.0],
        &[PointerCtl::Release {
            button: button::LEFT,
        }],
    );
    let h = heard.clone();
    wait("the toolbar selected", || {
        h.lock().unwrap().1.last() == Some(&vec![bar])
    });
    let moved = ([home.0[0] + 40.0, home.0[1] - 100.0], home.1);
    wait("the toolbar moved by its body", || {
        item_box(&mut stage, bar) == Some(moved)
    });
    assert_eq!(
        *pressed.lock().unwrap(),
        1,
        "the card heard nothing in edit mode"
    );
    let toggle = [TOGGLE[0] + 40.0, TOGGLE[1] - 100.0];
    pointer(&mut stage, toggle, &[PointerCtl::Motion]);
    pointer(&mut stage, toggle, &PRESS);
    let h = heard.clone();
    wait("edit mode off through the toggle", || {
        h.lock().unwrap().0 == [true, false]
    });
    idle(&mut stage, "at the end");
    assert_eq!(*pressed.lock().unwrap(), 1);
    stage.stop().expect("clean stop");
    content.join().expect("content stops");
    drop(dynamics);
}

/// Stage DS-46 with EL-41 on the real Stage: on an output 400 px wide the toolbar's pinned box is
/// kept inside the usable rectangle, Content lays it out at that width, and the controls after the
/// Edit toggle scroll sideways, as the old toolbar's row did: the wheel over a control scrolls the
/// row to its end, where a real press on "Zoom in", the last control, zooms the canvas.
#[test]
fn on_a_narrow_output_the_toolbar_scrolls_its_controls_sideways() {
    use lince_stage::host::headless::HeadlessOutput;
    let _serial = serial();
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let mut cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    cfg.outputs = vec![HeadlessOutput {
        name: "N".into(),
        width: 400,
        height: 480,
        period_ns: 4_166_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let (mut stage, grants, [bar]) = spawn_null(cfg, stage_ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        [s.add_item(
            canvas,
            Pose::flat(0.0, 0.0),
            [toolbar::SIZE[0] * 0.5, toolbar::SIZE[1] * 0.5, 0.0],
            0,
            Authority::Authored,
        )
        .expect("toolbar")]
    })
    .expect("the null host starts");
    let seen: Arc<Mutex<(usize, f64)>> = Arc::new(Mutex::new((0, 1.0)));
    let s1 = seen.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ws = Workspace::install(&mut c.w, Env::default());
        let d = Workspace::defaults()
            .into_iter()
            .find(|d| d.kind == Kind::Toolbar)
            .expect("the toolbar's default");
        ws.declare(&mut c.w, bar, Kind::Toolbar, d.title, 0);
        ws.apply(&mut c.w, bar, &d);
        let m = ws.model();
        c.w.on_turn_end(Rc::new(move |w: &mut World| {
            let zoom = w
                .peek(m.zooms)
                .and_then(|z| z.get(&0).copied())
                .unwrap_or(1.0);
            *s1.lock().unwrap() = (lince_controls::popup::open_popups().len(), zoom);
        }));
        c.run(content_ends, None);
    });
    wait("the toolbar drawn", || drawn(&mut stage, bar));
    idle(&mut stage, "at start");
    let b = item_box(&mut stage, bar).expect("the toolbar's box");
    assert_eq!(
        b.1,
        [400.0, toolbar::SIZE[1]],
        "kept inside the 400 px output"
    );
    let mid_y = 480.0 - f64::from(toolbar::PAD + toolbar::CONTROL_H * 0.5);
    let first = [
        f64::from(toolbar::PAD + toolbar::EDIT_W + toolbar::GAP) + 10.0,
        mid_y,
    ];
    let (last, last_w) = *toolbar::CONTROLS.last().expect("the controls");
    assert_eq!(last, toolbar::Control::ZoomIn);
    let zoom_in = [
        400.0 - f64::from(toolbar::PAD) - f64::from(last_w) * 0.5,
        mid_y,
    ];
    pointer(&mut stage, first, &[PointerCtl::Motion]);
    pointer(
        &mut stage,
        first,
        &[PointerCtl::Wheel { steps: [0.0, 40.0] }],
    );
    idle(&mut stage, "scrolled to the end");
    pointer(&mut stage, zoom_in, &[PointerCtl::Motion]);
    pointer(&mut stage, zoom_in, &PRESS);
    let s = seen.clone();
    wait("the canvas zoomed in", || {
        (s.lock().unwrap().1 - 1.2).abs() < 1e-6
    });
    assert_eq!(seen.lock().unwrap().0, 0, "no popup: the row scrolls");
    idle(&mut stage, "at the end");
    stage.stop().expect("clean stop");
    content.join().expect("content stops");
    drop(dynamics);
}

/// The file picker on the real Stage (`05u` #40, stage DS-42, Content C-93): a requester's press
/// opens the interface's picker, which the Stage takes into its session (on top, taking the keys);
/// the keys choose a file in its list and Return confirms — the Stage's gesture — so the choice
/// reaches the Program as a gesture with its path, once.
#[test]
fn a_file_chosen_in_the_picker_reaches_the_program_through_the_stages_gesture_gate() {
    use lince_content::vocab::{FileMode, FileScope};
    use lince_controls::look;
    use lince_stage::shell::files::{FileOrigin, FilesCtl};
    use lince_workspace::picker::{Entry, Folders, Place};
    struct Home;
    impl Folders for Home {
        fn places(&self) -> Vec<Place> {
            vec![Place {
                name: "Home".into(),
                path: "/home/someone".into(),
            }]
        }
        fn list(&self, _dir: &std::path::Path) -> Result<Vec<Entry>, String> {
            Ok(vec![
                Entry {
                    name: "b.txt".into(),
                    folder: false,
                    size: 10,
                    modified: 0,
                },
                Entry {
                    name: "a.txt".into(),
                    folder: false,
                    size: 20,
                    modified: 0,
                },
            ])
        }
    }
    let _serial = serial();
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (mut stage, grants, [editor]) = spawn_null(cfg, stage_ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        [s.add_item(
            canvas,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("editor")]
    })
    .expect("the null host starts");
    let seen: Arc<Mutex<(Option<ItemId>, u32)>> = Arc::default();
    let s1 = seen.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ws = Workspace::install(
            &mut c.w,
            Env {
                folders: Some(Arc::new(Home)),
                ..Env::default()
            },
        );
        let asked = s1.clone();
        c.w.add_item(
            editor,
            "Code editor",
            Rc::new(move |w: &mut World, item, root| {
                let asked = asked.clone();
                look::make_button(w, root, Some("Open file".into()), move |w| {
                    let p = w.pick_file(item, FileMode::Read, FileScope::File, false);
                    asked.lock().unwrap().0 = p;
                });
            }),
        );
        c.w.set_immediate(editor, true);
        let (ws2, s2) = (ws.clone(), s1.clone());
        c.w.on_turn_end(Rc::new(move |w: &mut World| {
            let p = s2.lock().unwrap().0;
            if let Some(st) = p.and_then(|p| ws2.picker_state(w, p)) {
                s2.lock().unwrap().1 = w.peek(st.count).unwrap_or(0);
            }
        }));
        c.run(content_ends, None);
    });
    wait("the requester drawn", || drawn(&mut stage, editor));
    idle(&mut stage, "at start");
    pointer(&mut stage, [400.0, 240.0], &[PointerCtl::Motion]);
    pointer(&mut stage, [400.0, 240.0], &PRESS);
    let s = seen.clone();
    wait("the picker lists its folder", || {
        let g = s.lock().unwrap();
        g.0.is_some() && g.1 == 2
    });
    let picker = seen.lock().unwrap().0.expect("a picker");
    wait("the Stage holds the picker", || {
        item_box(&mut stage, picker).is_some()
    });
    let take = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::Files(FilesCtl::Take { reply: tx }));
        rx.recv_timeout(Duration::from_secs(5)).expect("reply")
    };
    assert!(take(&mut stage).is_empty());
    let key = |stage: &mut StageHandle, keysym: u32, code: u32| {
        for pressed in [true, false] {
            stage.send(StageCtl::KeyEvent {
                keysym,
                code,
                pressed,
                repeat: false,
                mods: lince_wire::Mods::default(),
                text: None,
                t_dev: 0,
            });
        }
    };
    key(&mut stage, 0xff54, 108);
    key(&mut stage, 0xff0d, 28);
    let mut got = Vec::new();
    wait("the choice reaches the Program", || {
        got.extend(take(&mut stage));
        !got.is_empty()
    });
    assert_eq!(got.len(), 1, "once");
    let g = &got[0];
    assert_eq!(
        (g.requester, g.paths.clone(), g.mode, g.scope, g.origin),
        (
            editor,
            vec![std::path::PathBuf::from("/home/someone/a.txt")],
            FileMode::Read,
            FileScope::File,
            FileOrigin::Picked
        )
    );
    idle(&mut stage, "after the picker closed");
    stage.stop().expect("clean stop");
    content.join().expect("content stops");
    drop(dynamics);
}

/// What Content reports of the elements it makes on demand, at the end of each turn.
#[derive(Clone, Debug, Default, PartialEq)]
struct OnDemand {
    /// Each compact group's strip: group, element, workspace.
    strips: Vec<(u32, ItemId, u8)>,
    /// The switcher's list, once made, and whether a session is open.
    list: Option<ItemId>,
    session: bool,
}

/// Three elements — "Notes", "Terminal", "Calendar" — on a canvas at zoom 1 over an 800 × 480
/// output (device = world + (400, 240)), with the components installed and nothing seeded: the tab
/// strips and the switcher's list are made on demand.
struct Tiled {
    stage: StageHandle,
    content: std::thread::JoinHandle<()>,
    /// Runs work on the Content thread: the Stage's commands, as a component runs them.
    poster: lince_content::jobs::Poster,
    seen: Arc<Mutex<OnDemand>>,
    items: [ItemId; 3],
    _dynamics: lince_wire::DynamicsEnds,
}

impl Tiled {
    fn command(&self, command: u32) {
        self.poster
            .post(move |w: &mut World| w.stage_command(command));
    }

    fn seen(&self) -> OnDemand {
        self.seen.lock().unwrap().clone()
    }

    /// The element with the keyboard, as the Stage holds it.
    fn focused(&mut self) -> Option<ItemId> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("probe")
            .focus_item
    }

    fn focus(&mut self, item: ItemId) {
        self.stage.send(StageCtl::Focus { item });
        wait("the keyboard on the element", || {
            self.focused() == Some(item)
        });
    }

    fn stop(self) {
        let Tiled {
            stage,
            content,
            _dynamics,
            ..
        } = self;
        stage.stop().expect("clean stop");
        content.join().expect("content stops");
        drop(_dynamics);
    }
}

fn tiled() -> Tiled {
    use lince_controls::look;
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (stage, grants, items) = spawn_null(cfg, stage_ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let mut item = |x: f64, y: f64, half: [f32; 3]| {
            s.add_item(
                canvas,
                Pose::flat(x, y),
                half,
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("an element")
        };
        [
            item(-250.0, -100.0, [100.0, 50.0, 0.0]),
            item(0.0, 120.0, [60.0, 40.0, 0.0]),
            item(250.0, 0.0, [150.0, 30.0, 0.0]),
        ]
    })
    .expect("the null host starts");
    let seen: Arc<Mutex<OnDemand>> = Arc::default();
    let s1 = seen.clone();
    let (ptx, prx) = mpsc::channel();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ws = Workspace::install(&mut c.w, Env::default());
        for (item, title) in items.into_iter().zip(["Notes", "Terminal", "Calendar"]) {
            c.w.add_item(
                item,
                title,
                Rc::new(move |w: &mut World, _item, root| {
                    look::make_button(w, root, Some(title.into()), |_w| {})
                }),
            );
            c.w.set_immediate(item, true);
        }
        c.w.on_turn_end(Rc::new(move |_w: &mut World| {
            let (tabs, list) = (ws.tabs_state(), ws.switcher_state());
            *s1.lock().unwrap() = OnDemand {
                strips: tabs.strips(),
                list: list.item.get(),
                session: list.is_open(),
            };
        }));
        ptx.send(c.w.poster())
            .expect("the test waits for the poster");
        c.run(content_ends, None);
    });
    let poster = prx
        .recv_timeout(Duration::from_secs(10))
        .expect("Content started");
    Tiled {
        stage,
        content,
        poster,
        seen,
        items,
        _dynamics: dynamics,
    }
}

/// Stage DS-87 with EL-55 on the real Stage: two elements share a tile; Content hears the group,
/// makes its tab strip and asks for the band; the Stage keeps the strip at the top of the tile, as
/// wide as it, the shown member below. A real press on a tab shows that member and gives it the
/// keyboard; when the group ends the strip goes. Nothing is composed at rest at any step.
#[test]
fn a_compact_groups_tabs_sit_in_the_band_above_its_tile_and_a_real_press_shows_a_member() {
    use lince_wire::screen::command;
    use lince_workspace::tabs;
    let _serial = serial();
    let mut t = tiled();
    let [a, b, c] = t.items;
    wait("the elements drawn", || {
        drawn(&mut t.stage, a) && drawn(&mut t.stage, b) && drawn(&mut t.stage, c)
    });
    idle(&mut t.stage, "at start");
    assert_eq!(
        t.seen(),
        OnDemand::default(),
        "no group and no session: nothing made"
    );
    let slot = [400.0f32, 480.0];
    t.command(command::LAYOUT_COLUMNS);
    wait("A in the first column", || {
        item_box(&mut t.stage, a) == Some(([-200.0, 0.0], slot))
    });
    wait("C in the third", || {
        item_box(&mut t.stage, c) == Some(([600.0, 0.0], slot))
    });
    t.focus(b);
    t.command(command::TAB_JOIN_LEFT);
    wait("Content made the group's strip", || {
        t.seen().strips.len() == 1
    });
    let (_group, strip, workspace) = t.seen().strips[0];
    assert_eq!(workspace, 0, "in the group's workspace");
    let band = (
        [-200.0, -240.0 + f64::from(tabs::HEIGHT) * 0.5],
        [400.0, tabs::HEIGHT],
    );
    let rest = (
        [-200.0, f64::from(tabs::HEIGHT) * 0.5],
        [400.0, 480.0 - tabs::HEIGHT],
    );
    wait("the strip in its band", || {
        item_box(&mut t.stage, strip) == Some(band)
    });
    wait("B below the strip", || {
        item_box(&mut t.stage, b) == Some(rest)
    });
    wait("C keeps its whole tile beside them", || {
        item_box(&mut t.stage, c) == Some(([200.0, 0.0], slot))
    });
    wait("the strip drawn", || drawn(&mut t.stage, strip));
    idle(&mut t.stage, "with the strip shown");
    assert_eq!(t.focused(), Some(b), "the shown member has the keyboard");
    let tab_a = [
        f64::from(tabs::PAD + tabs::TAB_MAX * 0.5),
        f64::from(tabs::HEIGHT) * 0.5,
    ];
    pointer(&mut t.stage, tab_a, &[PointerCtl::Motion]);
    pointer(&mut t.stage, tab_a, &PRESS);
    wait("A below the strip", || {
        item_box(&mut t.stage, a) == Some(rest)
    });
    wait("A has the keyboard", || t.focused() == Some(a));
    assert_eq!(
        item_box(&mut t.stage, strip),
        Some(band),
        "the strip stays in its band"
    );
    assert_eq!(t.seen().strips.len(), 1, "the same strip");
    idle(&mut t.stage, "after the tab's press");
    let tab_b = [
        f64::from(tabs::PAD + tabs::TAB_MAX + tabs::GAP + tabs::TAB_MAX * 0.5),
        f64::from(tabs::HEIGHT) * 0.5,
    ];
    pointer(&mut t.stage, tab_b, &[PointerCtl::Motion]);
    pointer(&mut t.stage, tab_b, &PRESS);
    wait("B has the keyboard again", || t.focused() == Some(b));
    idle(&mut t.stage, "after the second tab's press");
    t.command(command::TAB_DETACH);
    wait("Content let the strip go", || t.seen().strips.is_empty());
    wait("A has its whole tile again", || {
        item_box(&mut t.stage, a) == Some(([-200.0, 0.0], slot))
    });
    idle(&mut t.stage, "after the group ended");
    t.stop();
}

/// Stage DS-89 with EL-56 on the real Stage: the logo key with Tab opens a session; Content hears
/// it and shows its list over the output, which never takes the keyboard; a real press on a row
/// asks the Stage for that entry, which ends the session and hides the list; the next session
/// shows the same element again, and letting the logo key go ends it. Nothing is composed at rest.
#[test]
fn the_switchers_list_shows_over_the_output_and_a_real_press_on_a_row_switches() {
    use lince_workspace::switcher;
    const TAB: u32 = 0xff09;
    const SUPER_L: u32 = 0xffeb;
    let _serial = serial();
    let mut t = tiled();
    let [a, b, c] = t.items;
    wait("the elements drawn", || {
        drawn(&mut t.stage, a) && drawn(&mut t.stage, b) && drawn(&mut t.stage, c)
    });
    for item in [a, b, c] {
        t.focus(item);
    }
    idle(&mut t.stage, "at start");
    let key = |stage: &mut StageHandle, keysym: u32, pressed: bool, mods: u32| {
        stage.send(StageCtl::KeyEvent {
            keysym,
            code: 0,
            pressed,
            repeat: false,
            mods: lince_wire::Mods(mods),
            text: None,
            t_dev: lince_wire::now_ns(),
        });
    };
    key(&mut t.stage, TAB, true, lince_wire::Mods::SUPER);
    wait("Content shows the session", || t.seen().session);
    let list = t.seen().list.expect("the list's element");
    wait("the list fills the output", || {
        item_box(&mut t.stage, list) == Some(([400.0, 240.0], [800.0, 480.0]))
    });
    wait("the list drawn", || drawn(&mut t.stage, list));
    idle(&mut t.stage, "with the list shown");
    assert_eq!(t.focused(), Some(c), "the list never takes the keyboard");
    let card_h = switcher::CHROME + 3.0 * switcher::ROW_H;
    let rows_top =
        (480.0 - card_h) * 0.5 + switcher::PAD + 21.0 + switcher::GAP + 16.0 + switcher::GAP;
    let third = [
        400.0,
        f64::from(rows_top + 2.0 * switcher::ROW_H + (switcher::ROW_H - 4.0) * 0.5),
    ];
    pointer(&mut t.stage, third, &[PointerCtl::Motion]);
    pointer(&mut t.stage, third, &PRESS);
    wait("A has the keyboard", || t.focused() == Some(a));
    wait("the session ended", || !t.seen().session);
    key(&mut t.stage, TAB, false, lince_wire::Mods::SUPER);
    key(&mut t.stage, SUPER_L, false, 0);
    idle(&mut t.stage, "after the press on a row");
    key(&mut t.stage, TAB, true, lince_wire::Mods::SUPER);
    wait("the next session shows", || t.seen().session);
    assert_eq!(t.seen().list, Some(list), "the same element");
    wait("the list drawn again", || drawn(&mut t.stage, list));
    idle(&mut t.stage, "with the list shown again");
    key(&mut t.stage, TAB, false, lince_wire::Mods::SUPER);
    key(&mut t.stage, SUPER_L, false, 0);
    wait("the session ended by the release", || !t.seen().session);
    wait("C has the keyboard", || t.focused() == Some(c));
    idle(&mut t.stage, "at the end");
    t.stop();
}
