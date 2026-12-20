use lince_ailuros::processor::parallel::{Cost, Device, Engine, Policy, compare};
use lince_mixed_signal::hdl::sv::pixels::Vector;
fn device(engine: Engine) -> Device {
    Device {
        engine,
        mhz: 1000,
        lanes: 8,
        residents: 3,
        banks: 8,
        stride: 1,
        shared_bytes: 4096,
        link_bytes: 8,
        setup_cycles: 1,
        policy: Policy::RoundRobin,
        energy: Cost {
            idle_mw: 10.,
            lane_pj: 1.,
            shared_pj: 3.,
            link_pj: 2.,
            issue_pj: 5.,
        },
    }
}
#[test]
fn same_tile_tail_saturation_and_contention() {
    let mut v = Vec::new();
    for n in 0..67u8 {
        v.push(Vector {
            ns: n as u64,
            pixel: 200,
            bias: n,
        })
    }
    let vector = device(Engine::Vector { vlen_bits: 128 });
    let gpu = device(Engine::Array { warp: 32 });
    let result = compare(&v, 0, vector, gpu).unwrap();
    for p in [&result.vector, &result.array] {
        assert_eq!(p.first_difference, None);
        assert_eq!(p.values, v.iter().map(Vector::expected).collect::<Vec<_>>());
        assert_eq!(p.bytes, 201);
        assert_eq!(p.saturated, 11);
        assert_eq!(p.bank_conflicts, 0);
        assert_eq!(p.group_at(66).unwrap().count, 3);
        assert_eq!(
            p.elapsed_cycles,
            p.groups.iter().map(|g| g.phases[5][1]).max().unwrap()
        );
    }
    assert_eq!(result.vector.vxsat, Some(true));
    let skew = compare(
        &v,
        0,
        vector,
        Device {
            stride: 8,
            policy: Policy::Oldest,
            ..gpu
        },
    )
    .unwrap();
    assert_eq!(result.array.values, skew.array.values);
    assert!(skew.array.bank_conflicts > 0);
    assert!(skew.array.shared_cycles > result.array.shared_cycles);
    assert!(skew.array.elapsed_ns > result.array.elapsed_ns);
    let slow = compare(
        &v,
        0,
        vector,
        Device {
            link_bytes: 1,
            setup_cycles: 60,
            ..gpu
        },
    )
    .unwrap();
    assert!(slow.array.queue_cycles[0] > 0);
    assert!(slow.array.idle_nj > result.array.idle_nj);
    assert!(
        compare(
            &v,
            0,
            vector,
            Device {
                shared_bytes: 63,
                ..gpu
            }
        )
        .is_err()
    );
}
#[test]
fn first_release_delay_adds_idle_energy_once() {
    let input = |ns| {
        [Vector {
            ns,
            pixel: 250,
            bias: 16,
        }]
    };
    let a = device(Engine::Vector { vlen_bits: 256 });
    let b = device(Engine::Array { warp: 16 });
    let early = compare(&input(0), 0, a, b).unwrap();
    let late = compare(&input(2000), 0, a, b).unwrap();
    assert_eq!(
        late.vector.elapsed_cycles - early.vector.elapsed_cycles,
        2000
    );
    assert_eq!(late.vector.dynamic_nj, early.vector.dynamic_nj);
    assert!((late.vector.idle_nj - early.vector.idle_nj - 20.).abs() < 1e-8);
}
