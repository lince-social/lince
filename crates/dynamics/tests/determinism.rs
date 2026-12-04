//! The same commands give the same motion (Y2): two worlds fed one script agree bit for bit at
//! every tick, and a recorded log replays to the same state (`05g` §1, `04d` P9).

use lince_dynamics::{
    AreaRules, AreaSpec, BodySpec, Decimal, Force, ForceKind, ForceLaw, GraphLayout, Outbox, Pose,
    QuantityOp, RecordSet, Rule, Vel, World, WorldCmd, WorldLog, WorldSettings, replay,
};
use std::sync::Arc;

fn lcg(seed: &mut u64) -> f64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    ((*seed >> 11) as f64) / ((1u64 << 53) as f64)
}

/// The commands of tick `t` of a busy scene: a relation view of 60 cards with links, an
/// attracting Area with rules, a drag through the cluster, an Area moved, a card opened.
fn script(t: u64) -> Vec<WorldCmd> {
    let mut v = Vec::new();
    match t {
        0 => {
            let mut g = AreaSpec::rect([0.0, 0.0], [4_000.0, 4_000.0]);
            g.graph = Some(GraphLayout::default());
            v.push(WorldCmd::SetArea {
                area: 1,
                spec: Box::new(g),
            });
            let mut a = AreaSpec::rect([1_500.0, 0.0], [300.0, 300.0]);
            a.forces.push(Force {
                kind: ForceKind::Attract,
                law: ForceLaw::Simple,
                strength: 400.0,
                target: None,
            });
            a.selector = Some(Arc::new(RecordSet::from_query_order(
                (0..60).filter(|r| r % 3 == 0),
            )));
            v.push(WorldCmd::SetArea {
                area: 2,
                spec: Box::new(a),
            });
            let rule = Rule {
                quantity: Some(QuantityOp::Add(Decimal::int(1))),
                ..Rule::default()
            };
            v.push(WorldCmd::SetRules {
                area: 2,
                rules: Some(Box::new(AreaRules {
                    entry: Some(rule),
                    leaving: None,
                    enabled: true,
                    filter: None,
                })),
            });
            let mut seed = 42u64;
            for i in 0..60u32 {
                let mut s = BodySpec::card(
                    lcg(&mut seed) * 2_400.0 - 1_200.0,
                    lcg(&mut seed) * 1_600.0 - 800.0,
                    280.0,
                    112.0,
                );
                s.record = Some(i as u64);
                v.push(WorldCmd::AddBody { row: i, spec: s });
            }
            let links: Vec<(u32, u32)> = (0..60u32).map(|i| (i, (i * 7 + 3) % 60)).collect();
            v.push(WorldCmd::SetLinks {
                links: links.into(),
            });
        }
        100 => v.push(WorldCmd::Hold {
            row: 5,
            target: Pose::flat(-1_500.0, 0.0),
        }),
        101..=220 => v.push(WorldCmd::Hold {
            row: 5,
            target: Pose::flat(
                -1_500.0 + (t - 100) as f64 * 25.0,
                ((t as f64) * 0.05).sin() * 300.0,
            ),
        }),
        221 => v.push(WorldCmd::Release {
            row: 5,
            vel: None,
            cancel: false,
        }),
        300 => {
            let mut a = AreaSpec::rect([-1_000.0, 500.0], [300.0, 300.0]);
            a.forces.push(Force {
                kind: ForceKind::Attract,
                law: ForceLaw::Newtonian,
                strength: 2_000.0,
                target: None,
            });
            a.selector = Some(Arc::new(RecordSet::from_query_order(0..60)));
            v.push(WorldCmd::SetArea {
                area: 2,
                spec: Box::new(a),
            });
        }
        400 => v.push(WorldCmd::Resize {
            row: 7,
            size: [600.0, 300.0],
        }),
        _ => {}
    }
    v
}

type Frame = Vec<(u32, [u64; 3], [u32; 4], [u32; 3])>;

fn bits(poses: &[(u32, Pose, Vel)]) -> Frame {
    poses
        .iter()
        .map(|(r, p, v)| {
            (
                *r,
                p.pos.map(f64::to_bits),
                p.rot.map(f32::to_bits),
                v.lin.map(f32::to_bits),
            )
        })
        .collect()
}

fn run(w: &mut World, ticks: u64) -> (Vec<Frame>, Vec<String>) {
    let mut frames = Vec::new();
    let mut events = Vec::new();
    let mut out = Outbox::default();
    let mut poses = Vec::new();
    for t in 0..ticks {
        for cmd in script(t) {
            w.apply(cmd, &mut out);
        }
        w.step(&mut out);
        poses.clear();
        w.drain_changed(&mut poses);
        frames.push(bits(&poses));
        events.push(format!("{:?}{:?}", out.stage, out.content));
        out.clear();
    }
    (frames, events)
}

#[test]
fn the_same_commands_give_the_same_motion_bit_for_bit() {
    let mut a = World::new(1, WorldSettings::default());
    let mut b = World::new(1, WorldSettings::default());
    let (fa, ea) = run(&mut a, 600);
    let (fb, eb) = run(&mut b, 600);
    let moving = fa.iter().filter(|f| !f.is_empty()).count();
    assert!(moving > 500, "the scene moves: {moving} ticks with motion");
    for t in 0..fa.len() {
        assert_eq!(fa[t], fb[t], "poses differ at tick {t}");
        assert_eq!(ea[t], eb[t], "events differ at tick {t}");
    }
    assert!(
        ea.iter().any(|e| e.contains("Write")),
        "the triggers fired during the run"
    );
}

#[test]
fn a_recorded_log_replays_to_the_same_state() {
    let settings = WorldSettings::default();
    let mut live = World::new(3, settings.clone());
    live.record_log(true);
    run(&mut live, 480);
    let log = WorldLog {
        world: 3,
        settings,
        log: live.take_log(),
        final_tick: live.tick(),
    };
    let again = replay(&log);
    assert_eq!(again.tick(), live.tick());
    let (mut x, mut y) = (Vec::new(), Vec::new());
    live.all_poses(&mut x);
    again.all_poses(&mut y);
    assert_eq!(bits(&x), bits(&y));
}

#[test]
fn a_different_command_gives_a_different_motion() {
    let mut a = World::new(1, WorldSettings::default());
    run(&mut a, 150);
    let mut b = World::new(1, WorldSettings::default());
    let mut out = Outbox::default();
    for t in 0..150 {
        for cmd in script(t) {
            b.apply(cmd, &mut out);
        }
        if t == 0 {
            b.apply(
                WorldCmd::Move {
                    row: 30,
                    pose: Pose::flat(0.5, 0.0),
                },
                &mut out,
            );
        }
        b.step(&mut out);
    }
    let (mut x, mut y) = (Vec::new(), Vec::new());
    a.all_poses(&mut x);
    b.all_poses(&mut y);
    assert_ne!(bits(&x), bits(&y));
}
