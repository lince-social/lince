use super::*;

fn picture(lynx: &mut Lynx, edge: usize) -> Vec<u8> {
    let mut pixels = vec![0; edge * edge * 4];
    lynx.draw(edge, &mut pixels);
    pixels
}

#[test]
fn turning_and_changing_style_do_not_unpause() {
    let mut lynx = Lynx::default();
    lynx.act(Action::Pause);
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
    lynx.act(Action::Style);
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
    lynx.act(Action::Style);
    let black = picture(&mut lynx, 192);
    assert!(black.as_chunks::<4>().0.iter().any(|p| p == &[255; 4]));
    lynx.act(Action::Style);
    assert_eq!(picture(&mut lynx, 192), white);
    lynx.act(Action::Right);
    assert!(lynx.paused());
    assert_ne!(picture(&mut lynx, 192), white);
}

#[test]
fn fractional_frames_survive_the_loop_and_changes_of_action() {
    let mut l = Lynx::default();
    let photo = picture(&mut l, 192);
    l.advance(Duration::from_millis(15));
    let second = picture(&mut l, 192);
    assert_ne!(photo, second);
    l.act(Action::Swat);
    assert_eq!(second, picture(&mut l, 192));
    l.frame = l.model.end as f64 - 0.125;
    l.motion = Motion::Walk;
    l.advance(Duration::from_nanos(41666667));
    assert!((l.frame - l.model.begin as f64 - 0.875).abs() < 1e-5);
    l.act(Action::Play);
    l.frame = l.model.starts[10] as f64 - 0.5;
    l.advance(Duration::from_nanos(41666667));
    assert!((l.frame - 0.5).abs() < 1e-5);
}

#[test]
fn transitions_play_once_and_walking_from_rest_starts_by_getting_up() {
    let mut l = Lynx::default();
    for (action, expected) in [
        (Action::Jump, Motion::Idle),
        (Action::Swat, Motion::Idle),
        (Action::Rest, Motion::Rest),
        (Action::Rest, Motion::Idle),
        (Action::Rest, Motion::Rest),
    ] {
        l.act(action);
        for _ in 0..10 {
            l.advance(Duration::from_millis(250));
        }
        assert_eq!(l.motion, expected);
    }
    l.act(Action::Walk);
    assert_eq!(l.motion, Motion::GetUp);
    for _ in 0..6 {
        l.advance(Duration::from_millis(250));
    }
    assert_eq!(l.motion, Motion::SetOff);
    for _ in 0..10 {
        l.advance(Duration::from_millis(250));
    }
    assert_eq!(l.motion, Motion::Walk);
}

#[test]
fn a_turn_keeps_each_action_inside_the_picture() {
    let mut l = Lynx::default();
    let side = 128;
    for frame in [0., 108., 155., 184., 249., 383., 428., 523., 737.] {
        l.frame = frame;
        for angle in 0..18 {
            l.yaw = std::f32::consts::TAU * angle as f32 / 18.;
            let rgba = picture(&mut l, side);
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
        let mut pixels = picture(&mut lynx, edge);
        let mut times = Vec::with_capacity(720);
        for _ in 0..720 {
            let start = Instant::now();
            lynx.advance(Duration::from_nanos(16_666_667));
            lynx.draw(edge, &mut pixels);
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
