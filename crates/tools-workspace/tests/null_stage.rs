//! The toolbar through the real Stage on its null host: pinned to the screen (an overlay view over
//! the canvas, one unit per logical px), a real click routed by the Stage's own hit test into its
//! Edit toggle, and nothing composed while nothing changes (`04` principle 6; `05ah` step 6).

use lince_content::content::Content;
use lince_stage::harness::{spawn_null, NullStageConfig};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::PointerCtl;
use lince_tools_workspace::{toolbar, Env, Kind, Workspace};
use lince_wire::button;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[test]
fn a_pinned_toolbar_takes_a_real_click_and_an_idle_screen_composes_nothing() {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig { fonts: Some(fonts.clone()), ..NullStageConfig::default() };
    // The null host's output is 800 × 480; the usable rectangle starts under a 40 px bar.
    let (mut stage, grants, item) = spawn_null(cfg, stage_ends, |s| {
        let canvas = s.add_workspace();
        let pinned = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_overlay_view(0, pinned);
        s.add_item(pinned, Pose::flat(400.0, 260.0), [400.0, 220.0, 0.0], 0, Authority::Authored).expect("the toolbar's placement")
    })
    .expect("the null host starts");
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let ws = Workspace::install(&mut c.w, Env::default());
        c.w.add_item(item, "Workspace controls", ws.builder(Kind::Toolbar));
        let c = c.run(content_ends, None);
        // The Stage took `SetEditMode(true)` and confirmed it: every tool heard `Mode`.
        ws.edit_mode(&c.w)
    });
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)), "the screen comes to rest");
    let frames = |s: &lince_stage::harness::StageHandle| s.status.frames[0].load(Ordering::Relaxed);
    let f0 = frames(&stage);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(frames(&stage), f0, "an idle screen composes nothing");
    // The Edit toggle: the toolbar's first control, 120 × 40 at the row's bottom-left, 4 px in.
    let pos = [4.0 + toolbar::EDIT_W as f64 * 0.5, 480.0 - toolbar::PAD as f64 - toolbar::CONTROL_H as f64 * 0.5];
    for kind in [PointerCtl::Motion, PointerCtl::Press { button: button::LEFT }, PointerCtl::Release { button: button::LEFT }] {
        stage.send(StageCtl::Pointer { output: 0, pos, kind });
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)));
    let f1 = frames(&stage);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(frames(&stage), f1, "idle again");
    stage.stop().expect("clean stop");
    let edit = content.join().expect("content stops");
    drop(dynamics);
    assert!(edit, "the real click reached the Edit toggle, and the Stage turned edit mode on");
}
