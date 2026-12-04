//! F5's effects on a Stage with no GPU (the 3D workstream's DW-28): a program is checked off the
//! Stage thread and its findings reach whoever showed it, with their lines; an edited program that
//! fails leaves the shown one running (R33); a program that never reads its time is known as one
//! image; no slice runs without a device; a hidden effect goes.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::spatial::{Cadence, EffectsProbe, WorldCtl};
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

fn wait(what: &str, f: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < PATIENCE, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn effects(stage: &mut StageHandle) -> EffectsProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Effects { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

#[test]
fn a_program_is_checked_off_the_stage_thread_and_a_failed_edit_leaves_the_shown_one() {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let moving = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv, 0.5 + 0.5 * sin(t), 1.0);\n}\n";
    let (mut stage, _grants, (item, stats)) =
        spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            let item = s
                .add_item(
                    ws,
                    Pose::flat(0.0, 0.0),
                    [100.0, 50.0, 0.0],
                    0xFF80_8080,
                    Authority::Authored,
                )
                .expect("card");
            let stats = s
                .show_effect(v, item, moving, Cadence::EveryFrame, None)
                .expect("shown");
            (item, stats)
        })
        .expect("stage");
    wait("the program is checked", || {
        stats.state.load(Ordering::Relaxed) == 1
    });
    assert!(stats.ops_bound.load(Ordering::Relaxed) > 0);
    assert_eq!(
        stats.animated.load(Ordering::Relaxed),
        1,
        "it reads its time"
    );
    let looped = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var s = 0.0;\n    loop { s += 1.0; if s > 3.0 { break; } }\n    return vec4<f32>(s);\n}\n";
    stage.send(StageCtl::World(WorldCtl::EffectSource {
        view: 0,
        item,
        source: looped.into(),
    }));
    wait("the edit's findings", || {
        stats.diagnostics.lock().is_ok_and(|d| !d.is_empty())
    });
    let found = stats.diagnostics.lock().expect("diagnostics").clone();
    assert!(
        found
            .iter()
            .any(|d| d.line == Some(3) && d.message.contains("loop")),
        "{found:?}"
    );
    assert_eq!(
        stats.state.load(Ordering::Relaxed),
        1,
        "the shown program keeps running"
    );
    let still = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }";
    stage.send(StageCtl::World(WorldCtl::EffectSource {
        view: 0,
        item,
        source: still.into(),
    }));
    wait("the still program replaces it", || {
        stats.animated.load(Ordering::Relaxed) == 0
    });
    assert!(stats.diagnostics.lock().expect("diagnostics").is_empty());
    let probe = effects(&mut stage);
    assert_eq!(probe.after_frame + probe.alone, 0);
    assert_eq!((probe.views, probe.programs), (1, 1));
    assert!(probe.compiles >= 3, "{probe:?}");
    stage.send(StageCtl::World(WorldCtl::HideEffect { view: 0, item }));
    let t0 = Instant::now();
    while effects(&mut stage).views != 0 {
        assert!(t0.elapsed() < PATIENCE, "the effect goes");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(effects(&mut stage).programs, 0);
    stage.stop().expect("stops");
}

/// The Program's (effect, revision) given with a program (shell's DS-83): Content hears each check
/// — a failed one with its findings at their lines, a passing one with none — once per effect
/// shown, two effects sharing one program each hearing it.
#[test]
fn content_hears_the_check_of_each_effect_the_program_named() {
    use lince_wire::UiEvent;
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let looped = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var s = 0.0;\n    loop { s += 1.0; if s > 3.0 { break; } }\n    return vec4<f32>(s);\n}\n";
    let still = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }";
    let (stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = |s: &mut lince_stage::stage::Stage<_>, x: f64| {
            s.add_item(
                ws,
                Pose::flat(x, 0.0),
                [100.0, 50.0, 0.0],
                0xFF80_8080,
                Authority::Authored,
            )
            .expect("card")
        };
        let (a, b, c) = (card(s, 0.0), card(s, 300.0), card(s, 600.0));
        s.show_effect(v, a, looped, Cadence::EveryFrame, Some((7, 70)))
            .expect("shown");
        s.show_effect(v, b, still, Cadence::EveryFrame, Some((8, 80)))
            .expect("shown");
        s.show_effect(v, c, looped, Cadence::EveryFrame, Some((9, 90)))
            .expect("shown");
    })
    .expect("stage");
    let mut heard: Vec<(u64, u64, Vec<lince_wire::EffectDiagnostic>)> = Vec::new();
    let t0 = Instant::now();
    while heard.len() < 3 {
        assert!(t0.elapsed() < PATIENCE, "three checks heard: {heard:?}");
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::EffectChecked {
                effect,
                revision,
                diagnostics,
            } = e
            {
                heard.push((effect, revision, diagnostics));
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    heard.sort_by_key(|h| h.0);
    assert_eq!(
        (heard[0].0, heard[0].1, heard[2].0, heard[2].1),
        (7, 70, 9, 90)
    );
    for h in [&heard[0], &heard[2]] {
        assert!(
            h.2.iter()
                .any(|d| d.line == Some(3) && d.message.contains("loop")),
            "{h:?}"
        );
    }
    assert_eq!(
        heard[1],
        (8, 80, Vec::new()),
        "the program that passed has nothing to say"
    );
    stage.stop().expect("stops");
}
