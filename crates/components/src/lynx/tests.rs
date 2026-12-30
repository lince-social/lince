use super::*;

fn picture(lynx: &mut Lynx, edge: usize) -> Vec<u8> {
    let mut pixels = vec![0; edge * edge * 4];
    Painter::default().draw(lynx.view(), edge, &mut pixels);
    pixels
}

#[test]
fn turning_and_changing_style_do_not_unpause() {
    let mut lynx = Lynx::default();
    lynx.act(Action::Pause).unwrap();
    let white = picture(&mut lynx, 192);
    let count = white
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] == 255)
        .count();
    assert!(count > 3200, "{count} visible pixels");
    lynx.advance(Duration::from_secs(1));
    assert_eq!(picture(&mut lynx, 192), white);
    lynx.act(Action::Style).unwrap();
    let ice = picture(&mut lynx, 192);
    assert!(
        ice.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[2] > 0 && p[3] < 255)
            .count()
            > 3000
    );
    assert!(ice.as_chunks::<4>().0.iter().all(|p| p[2] <= p[3]));
    lynx.act(Action::Style).unwrap();
    let black = picture(&mut lynx, 192);
    assert!(black.as_chunks::<4>().0.iter().any(|p| p == &[255; 4]));
    lynx.act(Action::Style).unwrap();
    assert_eq!(picture(&mut lynx, 192), white);
    lynx.act(Action::Right).unwrap();
    assert!(lynx.paused());
    assert_ne!(picture(&mut lynx, 192), white);
}

fn with_mode(mode: Mode) -> Lynx {
    Lynx::new(
        Rules {
            mode,
            ..Rules::default()
        },
        510813,
    )
    .unwrap()
}

fn run(l: &mut Lynx, seconds: f64) {
    l.advance(Duration::from_secs_f64(seconds));
}

#[test]
fn transitions_finish_once_and_hold_until_a_new_command() {
    let mut l = with_mode(Mode::Directed);
    for (action, expected) in [
        (Action::Jump, Motion::Standing),
        (Action::Swat, Motion::Standing),
        (Action::Lie, Motion::Lying),
        (Action::Lie, Motion::Lying),
        (Action::Sit, Motion::Sitting),
        (Action::Lie, Motion::Lying),
    ] {
        let before = picture(&mut l, 160);
        l.act(action).unwrap();
        assert_eq!(before, picture(&mut l, 160));
        run(&mut l, 3.8);
        assert_eq!(l.motion(), expected);
        assert_eq!(l.wake_after(), None);
        let held = l.scene();
        run(&mut l, 43200.);
        assert_eq!(l.scene(), held);
    }
    l.act(Action::Walk).unwrap();
    assert_eq!(l.motion(), Motion::Rising);
    run(&mut l, 1.525);
    assert_eq!(l.motion(), Motion::Walking);
    assert!((l.scene().sample.frame - 450.6).abs() < 0.0001);
    run(&mut l, 21.);
    assert_eq!(l.motion(), Motion::Standing);
    assert!(gait::length(l.scene().position) > 2.5);
}

#[test]
fn lie_down_elbows_have_clearance_and_support_through_interruptions() {
    let mut l = with_mode(Mode::Directed);
    l.act(Action::Lie).unwrap();
    run(&mut l, 0.56);
    let before = l.scene();
    l.act(Action::Jump).unwrap();
    l.act(Action::Sit).unwrap();
    assert_eq!(before, l.scene());
    assert_eq!(l.motion(), Motion::Lowering);
    run(&mut l, 1.14);
    assert_eq!(l.motion(), Motion::Rising);
    run(&mut l, 1.42);
    assert_eq!(l.motion(), Motion::Seating);
    run(&mut l, 1.25);
    assert_eq!(l.motion(), Motion::Sitting);
    l.act(Action::LookLeft).unwrap();
    run(&mut l, 0.52);
    let looking = picture(&mut l, 160);
    assert!(l.scene().gaze > 0.42);
    l.act(Action::Lie).unwrap();
    assert_eq!(looking, picture(&mut l, 160));
    run(&mut l, 4.5);
    assert_eq!(l.motion(), Motion::Lying);
}

#[test]
fn normal_stillness_is_not_a_short_clip_loop() {
    let mut l = Lynx::default();
    assert_eq!(l.motion(), Motion::Standing);
    assert!(l.wake_after().unwrap() >= Duration::from_secs(8));
    let mut decisions = 0;
    let mut glances = 0;
    let mut sleeping = 0;
    let mut motion = Motion::Standing;
    let mut last = 0;
    for second in 1..=86400 {
        run(&mut l, 1.);
        if l.scene().gaze.abs() > 0.1 {
            glances += 1;
        }
        if l.wake_after().is_some_and(|d| d > Duration::ZERO) {
            sleeping += 1;
        }
        if motion != l.motion() {
            if motion.posture().is_some() {
                assert!(
                    second - last >= 44,
                    "early departure {motion:?} {}",
                    second - last
                );
                decisions += 1;
            }
            motion = l.motion();
            last = second;
        }
    }
    assert!(glances > 500 && decisions > 80);
    assert!(sleeping > 70000, "{sleeping}");
}

#[test]
fn quiet_and_static_rules_keep_a_fixed_location() {
    let mut l = with_mode(Mode::Quiet);
    let mut seen = [false; 2];
    for _ in 0..7200 {
        run(&mut l, 1.);
        assert_eq!(l.scene().position, [0., 0.]);
        match l.motion() {
            Motion::Lying => seen[0] = true,
            Motion::Sitting => seen[1] = true,
            Motion::Walking | Motion::Swat | Motion::Mind | Motion::Jump => {
                panic!("quiet mode moved")
            }
            _ => (),
        }
    }
    assert_eq!(seen, [true, true]);
    assert!(l.act(Action::Push).is_err());
    for pose in Posture::ALL {
        let rules = Rules {
            mode: Mode::Static,
            pose: *pose,
            ..l.rules()
        };
        l.configure(rules).unwrap();
        let frozen = picture(&mut l, 192);
        run(&mut l, 86400.);
        assert_eq!(l.wake_after(), None);
        assert!(l.act(Action::Walk).is_err());
        assert_eq!(l.motion().posture(), Some(*pose));
        assert_eq!(picture(&mut l, 192), frozen);
    }
}

#[test]
fn steps_travel_in_world_space_and_respect_the_home_perimeter() {
    for mode in [Mode::Home, Mode::Roam] {
        let mut l = with_mode(mode);
        let mut max = 0f32;
        let mut fast = 0f32;
        for _ in 0..60 {
            let old = l.scene();
            l.act(Action::Walk).unwrap();
            let mut last = old;
            for _ in 0..720 {
                run(&mut l, 1. / 48.);
                let next = l.scene();
                let step = gait::length(gait::sub(next.position, last.position));
                assert!(step < 0.025, "step {step}");
                fast = fast.max(gait::turn(last.heading, next.heading).abs());
                max = max.max(gait::length(next.position));
                last = next;
                if l.motion() == Motion::Standing {
                    break;
                }
            }
            assert_eq!(l.motion(), Motion::Standing);
            assert!(gait::length(gait::sub(old.position, last.position)) > 1.6);
        }
        if mode == Mode::Home {
            assert!(max <= l.rules().radius + 0.001);
        } else {
            assert!(max > 10.);
        }
        assert!(fast < 0.14, "turn {fast}");
    }
}

#[test]
fn both_contact_and_mind_actions_move_the_same_object() {
    let mut l = with_mode(Mode::Directed);
    l.act(Action::Push).unwrap();
    let start = l.scene().ball;
    run(&mut l, 0.42);
    assert_eq!(l.scene().ball, start);
    run(&mut l, 0.66);
    let pushed = l.scene().ball;
    assert!(gait::length(pushed) > gait::length(start) + 0.8);
    l.act(Action::MindPull).unwrap();
    run(&mut l, 0.96);
    assert!(l.scene().lift > 0.2);
    assert!(gait::length(l.scene().ball) < gait::length(pushed));
    run(&mut l, 1.5);
    assert_eq!(l.scene().lift, 0.);
    l.act(Action::Pull).unwrap();
    run(&mut l, 1.1);
    assert!(gait::length(l.scene().ball) < 0.55);
    l.act(Action::MindPush).unwrap();
    run(&mut l, 2.1);
    assert!(gait::length(l.scene().ball) > 1.);
    let rules = Rules {
        mind: false,
        paw: false,
        ..l.rules()
    };
    l.configure(rules).unwrap();
    assert!(l.act(Action::MindPush).is_err() && l.act(Action::Pull).is_err());
}

#[test]
fn a_turn_keeps_each_action_inside_the_picture() {
    let mut l = Lynx::default();
    let side = 128;
    for frame in [0., 108., 155., 184., 249., 383., 428., 523., 737.] {
        let mut scene = l.scene();
        scene.show_ball = false;
        scene.sample.frame = frame;
        for angle in 0..18 {
            l.yaw = std::f32::consts::TAU * angle as f32 / 18.;
            let mut rgba = vec![0; 4 * side * side];
            Painter::default().draw(Frame { scene, ..l.view() }, side, &mut rgba);
            let pixels = rgba.as_chunks::<4>().0;
            assert!(pixels.iter().any(|pixel| pixel[3] == 255));
            for (i, pixel) in pixels.iter().enumerate() {
                let (x, y) = (i % side, i / side);
                if x == 0 || x == side - 1 || y == 0 || y == side - 1 {
                    assert_eq!(pixel[3], 0, "frame {frame} at yaw {} {x} {y}", l.yaw);
                }
            }
        }
    }
}

#[test]
#[ignore]
fn verify_blender_vertices() {
    use std::{env, fs};
    let bytes = fs::read(env::var_os("LYNX_VERTICES").unwrap()).unwrap();
    let m = Model::get();
    let mut pose = Skeleton::default();
    let vertices = &m.meshes[0].vertices;
    let mut reference = bytes.as_chunks::<12>().0.iter();
    assert_eq!(reference.len(), vertices.len() * m.starts[10]);
    let mut sum = 0.;
    let mut worst = 0f32;
    let mut at = (0, 0);
    for f in 0..m.starts[10] {
        pose.sample(m, f as f32, 1.);
        for (i, vert) in vertices.iter().enumerate() {
            let expected = reference.next().unwrap().as_chunks::<4>().0;
            let p = vert.skin(&pose.joints, pose.blink);
            let error = p
                .iter()
                .zip(expected)
                .map(|(value, b)| (value - f32::from_le_bytes(*b)).powi(2))
                .sum::<f32>();
            sum += error as f64;
            if error > worst {
                worst = error;
                at = (f + 1, i);
            }
        }
    }
    let rms = (sum / (m.starts[10] * vertices.len()) as f64).sqrt();
    println!(
        "Close mesh RMS {:.3} mm, maximum {:.3} mm at frame {}, vertex {}",
        1000. * rms,
        worst.sqrt() * 1000.,
        at.0,
        at.1
    );
    assert!(rms < 0.00025 && worst.sqrt() < 0.0015);
}

#[test]
#[ignore]
fn measure_playback() {
    use std::{hint::black_box, time::Instant};
    assert!(!cfg!(debug_assertions));
    for edge in [96, 256, 512] {
        let mut lynx = Lynx::default();
        lynx.act(Action::Play).unwrap();
        let mut pixels = picture(&mut lynx, edge);
        let mut times = Vec::with_capacity(720);
        let mut painter = Painter::default();
        for _ in 0..720 {
            let start = Instant::now();
            lynx.advance(Duration::from_nanos(16_666_667));
            painter.draw(lynx.view(), edge, &mut pixels);
            black_box(&pixels);
            times.push(start.elapsed().as_nanos() as u64);
        }
        times.sort_unstable();
        println!(
            "{edge}x{edge} CPU, 720 poses. Median {:.3} ms, 95th percentile {:.3} ms",
            times[360] as f64 / 1e6,
            times[684] as f64 / 1e6
        );
    }
}
