//! Synthetic embedded GLB. The same bytes go to the Wasm interpreter and the
//! registered method in the confined Laboratory worker.
use lince_laboratory::glb::{self, Geometry};
use lince_worker::{
    Budget, CHILD_COMMAND, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, Outcome,
    Request, Requirement, SealedBlob, Trust,
    guest::{GuestLimits, PAGE},
};

fn mesh(counts: &[usize]) -> Vec<u8> {
    let count = *counts.iter().max().unwrap();
    let mut bin = [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    bin.extend([2u8, 0, 1].into_iter().cycle().take(count));
    let mut accessors = vec![serde_json::json!({
        "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"
    })];
    let mut parts = Vec::new();
    for &corners in counts {
        parts.push(serde_json::json!({"attributes":{"POSITION":0},"indices":accessors.len()}));
        accessors.push(serde_json::json!({
            "bufferView":1,"componentType":5121,"count":corners,"type":"SCALAR"
        }));
    }
    let mut json = serde_json::to_vec(&serde_json::json!({
        "asset":{"version":"2.0"}, "buffers":[{"byteLength":bin.len()}],
        "bufferViews":[{"buffer":0, "byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":count}],
        "accessors":accessors, "meshes":[{"primitives":parts}]
    })).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut bytes = b"glTF".to_vec();
    bytes.extend(2u32.to_le_bytes());
    bytes.extend(((28 + json.len() + bin.len()) as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", json), (b"BIN\0", bin)] {
        bytes.extend((chunk.len() as u32).to_le_bytes());
        bytes.extend_from_slice(kind);
        bytes.extend(chunk);
    }
    bytes
}

fn check(result: &Geometry, size: usize) {
    assert_eq!(result.mapped, size);
    assert_eq!(result.primitives.len(), 2);
    for (i, p) in result.primitives.iter().enumerate() {
        assert_eq!((p.mesh, p.primitive, p.positions.len()), (0, i, 4095));
        for triangle in p.positions.chunks_exact(3) {
            assert_eq!(triangle, [[0., 1., 0.], [0., 0., 0.], [1., 0., 0.]]);
        }
    }
}

#[test]
fn all_primitives_share_one_wasm_fuel_and_corner_budget() {
    let bytes = mesh(&[4095, 4095]);
    let limits = GuestLimits {
        memory: 2 * PAGE,
        ..GuestLimits::IMPORTER
    };
    let geometry = glb::import(&bytes, limits).unwrap();
    check(&geometry, bytes.len());
    assert!(geometry.fuel_used > 0 && geometry.fuel_used < limits.fuel);
    let exact = GuestLimits {
        fuel: geometry.fuel_used,
        ..limits
    };
    check(&glb::import(&bytes, exact).unwrap(), bytes.len());
    for short in [
        GuestLimits {
            fuel: exact.fuel - 1,
            ..exact
        },
        GuestLimits {
            memory: exact.memory - 1,
            ..exact
        },
    ] {
        let err = glb::import(&bytes, short).err().unwrap();
        assert!(
            err.contains(if short.fuel < exact.fuel {
                "fuel limit"
            } else {
                "budget"
            }),
            "{err}"
        );
    }
    for bad in [mesh(&[4098]), mesh(&[4095, 4095, 3]), mesh(&[4094])] {
        assert!(
            glb::import(&bad, limits)
                .err()
                .unwrap()
                .contains("bounded triangle lists")
        );
    }
}

#[test]
fn bad_chunks_indices_and_nonfinite_coordinates_never_publish_geometry() {
    let good = mesh(&[3]);
    let n = good.len();
    for (at, replacement) in [
        (0, b"bad!".to_vec()),
        (12, u32::MAX.to_le_bytes().to_vec()),
        (n - 40, f32::NAN.to_le_bytes().to_vec()),
        (n - 2, vec![3]),
        (n - 1, vec![1]),
    ] {
        let mut input = good.clone();
        input[at..at + replacement.len()].copy_from_slice(&replacement);
        assert!(
            glb::method(&input, &[]).is_err(),
            "accepted corrupt byte {at}"
        );
    }
    assert!(glb::method(&good[..n - 1], &[]).is_err());
    assert!(glb::method(&good, &[]).is_ok());
}

#[test]
fn registered_glb_method_under_the_importer_limits() {
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        env!("CARGO_BIN_EXE_lince-laboratory-worker"),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let bytes = mesh(&[4095, 4095]);
    let limits = Limits::IMPORTER;
    let budget = Budget::new(limits.memory, limits.cores);
    let report = launcher.run(
        Request {
            name: "GLB corner limits".into(),
            job: Job::Method {
                name: glb::METHOD.into(),
                input: 0,
                parameters: vec![],
            },
            inputs: vec![Input::Sealed(
                SealedBlob::from_bytes("glb", &bytes).unwrap(),
            )],
            limits,
            readable: vec![],
            requirement: Requirement::Confined,
        },
        budget.reserve(&limits).unwrap(),
        &Cancel::new().unwrap(),
        &mut Discard,
    );
    assert_eq!(budget.free().memory, limits.memory);
    assert_eq!(budget.free().cores, limits.cores);
    eprintln!("{}", report.lines().join("\n"));
    if matches!(&report.outcome, Outcome::Refused(reason) if reason.starts_with("confinement is required"))
    {
        eprintln!("GLB confinement skipped: required kernel restrictions unavailable");
        return;
    }
    let Outcome::Completed(JobResult::Method { name, answer, .. }) = &report.outcome else {
        panic!("GLB worker failed: {:?}", report.outcome);
    };
    assert_eq!(
        report.enforcement.as_ref().unwrap().trust(),
        Trust::Confined
    );
    assert_eq!(name, glb::METHOD);
    check(&serde_json::from_slice(answer).unwrap(), bytes.len());
    assert!(report.ending.unwrap().within_budget());
}
