//! A dropdown's menu through the real Stage on its null host (no GPU): a real press on the toggle
//! opens the menu as a popup the Stage places in the screen layer; the keyboard moves into it and
//! chooses; a press outside closes it (`ShellEvent::PopupDismissed`); opening it again takes the
//! closed menu's id, so the Stage shows it in the same placement row (EL-29: rows are never
//! recycled); and nothing is composed while nothing changes (`05ah` step 6).

use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeKind;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::{Builder, World};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{ItemId, Lod, button, hit_flags};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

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

/// The rows the screen layers show Live (a popup is shown in the screen of its control's output).
fn screen_rows(stage: &mut StageHandle) -> Vec<u32> {
    stage.send(StageCtl::Redraw { output: 0 });
    (1..3)
        .filter_map(|v| stage.probe(v))
        .flat_map(|p| {
            p.visible
                .into_iter()
                .filter(|(_, l)| *l == Lod::Live)
                .map(|(r, _)| r)
        })
        .collect()
}

/// Where the first pressable region of canvas item `item` is on the screen: the canvas is at zoom
/// 1 centred on the origin of an 800 × 480 output, so a world point shows 400, 240 px further on.
fn control_on_screen(stage: &mut StageHandle, item: ItemId) -> [f64; 2] {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item, reply: tx });
    let probe = rx.recv_timeout(Duration::from_secs(2)).expect("a probe");
    let map = &probe.maps.first().expect("the item's hit map").1;
    let r = map
        .regions()
        .iter()
        .find(|r| r.flags & hit_flags::CLICK != 0 && r.node == 0)
        .expect("a pressable region");
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    let (centre, size) = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("a reply")
        .expect("a box");
    let x = centre[0] - f64::from(size[0]) * 0.5 + f64::from(r.rect[0] + r.rect[2] * 0.5);
    let y = centre[1] - f64::from(size[1]) * 0.5 + f64::from(r.rect[1] + r.rect[3] * 0.5);
    [x + 400.0, y + 240.0]
}

fn press(stage: &mut StageHandle, pos: [f64; 2]) {
    for kind in [
        PointerCtl::Motion,
        PointerCtl::Press {
            button: button::LEFT,
        },
        PointerCtl::Release {
            button: button::LEFT,
        },
    ] {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }
}

fn key(stage: &mut StageHandle, keysym: u32, code: u32) {
    for pressed in [true, false] {
        stage.send(StageCtl::KeyEvent {
            keysym,
            code,
            pressed,
            repeat: false,
            mods: lince_wire::Mods(0),
            text: None,
            t_dev: lince_wire::now_ns(),
        });
    }
}

const DOWN: (u32, u32) = (0xff54, 108);
const RETURN: (u32, u32) = (0xff0d, 28);

#[test]
fn a_menu_opens_as_a_popup_on_the_real_stage_closes_on_a_press_outside_and_reuses_its_id() {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (mut stage, grants, panel) = spawn_null(cfg, stage_ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            canvas,
            Pose::flat(0.0, 0.0),
            [200.0, 150.0, 0.0],
            0,
            Authority::Authored,
        )
        .expect("the panel")
    })
    .expect("the null host starts");
    let chosen: Arc<Mutex<Vec<usize>>> = Arc::default();
    let log = chosen.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let root = c.w.rt.root();
        let v = c.w.within(root, |w| w.signal(0usize));
        c.w.within(root, |w| {
            w.effect(move |w| {
                let x = w.get(v);
                log.lock().unwrap().push(x);
            })
        });
        let b: Builder = Rc::new(move |w: &mut World, _item, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(10.0),
                Visual::NONE,
            );
            let opts: Vec<Arc<str>> = ["Any", "Open", "Done"].into_iter().map(Arc::from).collect();
            lince_controls::select(w, col, "Condition", opts, v);
        });
        c.w.add_item(panel, "Panel", b);
        c.run(content_ends, None);
    });
    idle(&mut stage, "at start");
    let toggle = control_on_screen(&mut stage, panel);
    press(&mut stage, toggle);
    wait("the menu shows", || !screen_rows(&mut stage).is_empty());
    let first = screen_rows(&mut stage);
    idle(&mut stage, "with the menu open");
    key(&mut stage, DOWN.0, DOWN.1);
    idle(&mut stage, "in the menu");
    key(&mut stage, DOWN.0, DOWN.1);
    idle(&mut stage, "on the second choice");
    key(&mut stage, RETURN.0, RETURN.1);
    let log = chosen.clone();
    wait("\"Open\" chosen", || log.lock().unwrap().last() == Some(&1));
    wait("the menu closes", || screen_rows(&mut stage).is_empty());
    idle(&mut stage, "after choosing");
    press(&mut stage, toggle);
    wait("the menu shows again", || {
        !screen_rows(&mut stage).is_empty()
    });
    assert_eq!(
        screen_rows(&mut stage),
        first,
        "the second menu takes the first one's id and placement row (EL-29)"
    );
    idle(&mut stage, "with the menu open again");
    press(&mut stage, [700.0, 440.0]);
    wait("the menu closes on a press outside", || {
        screen_rows(&mut stage).is_empty()
    });
    idle(&mut stage, "after the press outside");
    stage.stop().expect("clean stop");
    content.join().expect("content stops");
    drop(dynamics);
    assert_eq!(
        chosen.lock().unwrap().as_slice(),
        [0, 1],
        "one choice, made once"
    );
}
