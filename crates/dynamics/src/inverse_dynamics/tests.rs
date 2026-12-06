use super::*;
use std::cell::Cell;

/// Four seconds at 100 Hz.
const SAMPLES: usize = 401;

fn never() -> bool {
    false
}

fn map() -> JointMap {
    JointMap {
        joints: ["Shoulder".to_string(), "Elbow".to_string()],
        segments: ["upper-arm".to_string(), "forearm".to_string()],
        structures: [
            vec!["S01".to_string(), "S02".to_string()],
            vec!["S04".to_string(), "S05".to_string()],
        ],
        anatomy: "lince-upper-limb-reference 1".to_string(),
    }
}

fn measured(seed: u64) -> (Chain, Motion, Load, Measurement) {
    let (chain, motion, load, noise) = bench_case();
    let m = synthetic(&chain, &motion, &load, noise, 100., SAMPLES, seed, 0.);
    (chain, motion, load, m)
}

#[test]
fn the_arm_takes_its_segments_from_the_table() {
    let chain = arm(70., 0.30, 0.25);
    chain.validate().unwrap();
    let (u, v) = (&chain.links[0], &chain.links[1]);
    assert!((u.mass - 1.96).abs() < 1e-12);
    assert!((v.mass - 1.54).abs() < 1e-12);
    assert!((u.inertia - 1.96 * (0.322_f64 * 0.30).powi(2)).abs() < 1e-12);
    assert!((v.inertia - 1.54 * (0.468_f64 * 0.25).powi(2)).abs() < 1e-12);
    assert_eq!((u.com, v.com), (0.436, 0.682));
}

#[test]
fn the_recursion_equals_the_lagrangian_on_exact_inputs() {
    let (chain, motion, load, _) = bench_case();
    for t in [0., 0.3, 1.1, 2.7, 3.9] {
        let k = motion.at(t);
        let f = hand_force(&chain, &load, &k);
        let exact = reference(&chain, &k, f, load.grip);
        let l = recursion(&chain, &k, f, load.grip, t);
        assert!(
            (l.shoulder_nm - exact[0]).abs() < 1e-9,
            "{t}: {l:?} {exact:?}"
        );
        assert!((l.elbow_nm - exact[1]).abs() < 1e-9, "{t}: {l:?} {exact:?}");
    }
    // At rest with the forearm horizontal, the elbow holds the forearm's and the load's weight.
    let still = Kinematics {
        q: [-PI / 2., PI / 2.],
        rate: [0., 0.],
        acceleration: [0., 0.],
    };
    let f = hand_force(&chain, &load, &still);
    let v = &chain.links[1];
    let statics = (v.mass * v.com * v.length + load.mass * load.grip) * GRAVITY;
    let l = recursion(&chain, &still, f, load.grip, 0.);
    assert!(
        (l.elbow_nm - statics).abs() < 1e-9,
        "{} {statics}",
        l.elbow_nm
    );
    assert!((l.elbow_n[1] - (v.mass + load.mass) * GRAVITY).abs() < 1e-9);
}

#[test]
fn the_estimate_meets_the_reference_and_carries_its_map() {
    for seed in [179, 180, 181] {
        let (chain, motion, load, m) = measured(seed);
        let e = estimate(&chain, &m, Settings::default(), &map(), Quota::default()).unwrap();
        assert_eq!(e.excluded, 15);
        assert_eq!(e.loads.len(), SAMPLES - 30);
        assert!((e.loads[0].time_s - 0.15).abs() < 1e-12);
        let c = compare(&chain, &motion, &load, &e);
        assert!(c.within(), "seed {seed}: {c:?}");
        assert!(c.peak > 5. && c.peak < 20., "{c:?}");
        assert_eq!(e.map, map());
        assert!(e.sources[0].starts_with("synthetic: 100 Hz"));
        assert_eq!(e.sources[1], SEGMENT_SOURCE);
        assert!(
            e.underdetermined
                .iter()
                .any(|u| u.starts_with("how each net moment"))
        );
        assert!(
            !e.underdetermined
                .iter()
                .any(|u| u.starts_with("the hand load"))
        );
    }
}

#[test]
fn without_noise_only_the_smoothing_bias_remains() {
    let (chain, motion, load, _) = bench_case();
    let quiet = Noise {
        marker: 0.,
        force: 0.,
    };
    let m = synthetic(&chain, &motion, &load, quiet, 100., SAMPLES, 1, 0.);
    let e = estimate(&chain, &m, Settings::default(), &map(), Quota::default()).unwrap();
    let c = compare(&chain, &motion, &load, &e);
    assert!(c.max[0] < 0.15 && c.max[1] < 0.15, "{c:?}");
}

#[test]
fn the_smoothing_window_is_swept() {
    let (chain, motion, load, m) = measured(179);
    for half_window in [10, 15, 20] {
        let e = estimate(
            &chain,
            &m,
            Settings { half_window },
            &map(),
            Quota::default(),
        )
        .unwrap();
        let c = compare(&chain, &motion, &load, &e);
        assert!(c.within(), "{half_window}: {c:?}");
        assert_eq!(e.loads.len(), SAMPLES - 2 * half_window);
    }
}

#[test]
fn the_uncertainty_is_exposed() {
    let (chain, motion, load, noise) = bench_case();
    let (u, stop) = uncertainty(
        &chain,
        &motion,
        &load,
        noise,
        SAMPLES,
        16,
        179,
        Quota::default(),
        never,
    )
    .unwrap();
    assert_eq!(stop, None);
    assert_eq!(u.replicas, 16);
    for j in 0..2 {
        assert!(u.sigma[j] > 1e-3 && u.sigma[j] < 0.25, "{u:?}");
        assert!(u.mean_error[j] <= 0.3, "{u:?}");
        assert!(u.parameters[j] > 1e-3 && u.parameters[j] < 2., "{u:?}");
    }
}

#[test]
fn an_unmeasured_load_is_underdetermined() {
    let (chain, motion, load, mut m) = measured(179);
    m.force = None;
    let e = estimate(&chain, &m, Settings::default(), &map(), Quota::default()).unwrap();
    assert!(
        e.underdetermined
            .iter()
            .any(|u| u.starts_with("the hand load"))
    );
    // The loads are those of an empty hand, and far from the loaded reference.
    let empty = Load {
        mass: 0.,
        grip: load.grip,
    };
    assert!(compare(&chain, &motion, &empty, &e).within());
    assert!(compare(&chain, &motion, &load, &e).max[1] > 1.);
}

#[test]
fn a_moving_shoulder_and_malformed_inputs_are_refused() {
    let (chain, motion, load, noise) = bench_case();
    let swaying = synthetic(&chain, &motion, &load, noise, 100., SAMPLES, 179, 0.02);
    assert!(matches!(
        estimate(
            &chain,
            &swaying,
            Settings::default(),
            &map(),
            Quota::default()
        ),
        Err(Refusal::BaseMoved { .. })
    ));
    let (_, _, _, m) = measured(179);
    let mut slow = m.clone();
    slow.rate_hz = 10.;
    assert!(matches!(
        estimate(&chain, &slow, Settings::default(), &map(), Quota::default()),
        Err(Refusal::Measurement(_))
    ));
    let mut short = m.clone();
    short.wrist.pop();
    assert!(matches!(
        estimate(
            &chain,
            &short,
            Settings::default(),
            &map(),
            Quota::default()
        ),
        Err(Refusal::Measurement(_))
    ));
    let mut broken = m.clone();
    broken.elbow[7][0] = f64::NAN;
    assert!(matches!(
        estimate(
            &chain,
            &broken,
            Settings::default(),
            &map(),
            Quota::default()
        ),
        Err(Refusal::Measurement(_))
    ));
    let few = synthetic(&chain, &motion, &load, noise, 100., 20, 179, 0.);
    assert!(matches!(
        estimate(&chain, &few, Settings::default(), &map(), Quota::default()),
        Err(Refusal::Measurement(_))
    ));
    let mut three = chain.clone();
    three.links.push(chain.links[1].clone());
    assert_eq!(
        estimate(&three, &m, Settings::default(), &map(), Quota::default()),
        Err(Refusal::Segments("exactly two segments"))
    );
    let tight = Quota {
        samples: 100,
        ..Quota::default()
    };
    assert_eq!(
        estimate(&chain, &m, Settings::default(), &map(), tight),
        Err(Refusal::Quota("samples a run"))
    );
}

#[test]
fn cancellation_and_quota_keep_the_replicas_done() {
    let (chain, motion, load, noise) = bench_case();
    let asked = Cell::new(0_u32);
    let (u, stop) = uncertainty(
        &chain,
        &motion,
        &load,
        noise,
        SAMPLES,
        16,
        179,
        Quota::default(),
        || {
            asked.set(asked.get() + 1);
            asked.get() > 3
        },
    )
    .unwrap();
    assert_eq!(stop, Some(Stop::Cancelled { replicas: 3 }));
    assert_eq!(u.replicas, 3);
    assert!(u.sigma[0] > 0.);
    let tight = Quota {
        replicas: 8,
        ..Quota::default()
    };
    assert_eq!(
        uncertainty(
            &chain, &motion, &load, noise, SAMPLES, 16, 179, tight, never
        )
        .err(),
        Some(Refusal::Quota("replicas a run"))
    );
    assert!(
        uncertainty(
            &chain,
            &motion,
            &load,
            noise,
            SAMPLES,
            1,
            179,
            Quota::default(),
            never
        )
        .is_err()
    );
}

#[test]
fn a_replay_is_identical() {
    let (chain, _, _, a) = measured(179);
    let (_, _, _, b) = measured(179);
    assert_eq!(a, b);
    let ea = estimate(&chain, &a, Settings::default(), &map(), Quota::default()).unwrap();
    let eb = estimate(&chain, &b, Settings::default(), &map(), Quota::default()).unwrap();
    assert_eq!(ea, eb);
    let (_, _, _, c) = measured(180);
    assert_ne!(a, c);
}
