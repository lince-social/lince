//! The producer is a separate process using only Python's standard library.
//! It never sees any of the Rust ONNX construction routines or test labels.
use super::*;
use lince_laboratory::geist::control::{
    model::Model,
    worker::{self as control, Import, ResultData, Task},
};
use lince_worker::{CHILD_COMMAND, Cancel, Launcher};
use std::process::Command;

#[test]
fn independently_fitted_onnx_matches_workers_decoding_masks_and_offline_reload() {
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()], scratch.path(),
    );
    let dispatch = |task| control::dispatch(&launcher,task,&Cancel::new().unwrap());
    for bounded in [false,true] {
        let mut python = Command::new("python3");
        python.current_dir(scratch.path())
            .args(["-IB","-c",include_str!("../../examples/fit_geist.py")]);
        if bounded { python.arg("--tanh"); }
        let data = python.output().unwrap();
        assert!(data.status.success(), "{}",String::from_utf8_lossy(&data.stderr));
        let input: Import = serde_json::from_slice(&data.stdout).unwrap();
        let Import::Onnx { bytes, examples } = &input else { unreachable!() };
        let info = Model::inspect_onnx(bytes).unwrap();
        assert_eq!(info.shape(),(2,3));
        assert_eq!(info.inputs[0].name,"hinge");
        assert_eq!(info.outputs[0].name,"logits");
        assert_eq!(info.operators.contains(&"Tanh".to_owned()),bounded);
        let ResultData::Policy { model, .. } =
            dispatch(Task::Import(input.clone())).unwrap().result else { unreachable!() };
        let loaded = Model::open(&model.bytes().unwrap()).unwrap();
        let mut private = loaded.prepare().unwrap();
        let mut logits = [0.;3];
        for sample in examples {
            private.infer(&sample.input,&mut logits).unwrap();
            for (&got,&expected) in logits.iter().zip(&sample.output) {
                assert!((got-expected).abs() < 1e-6);
            }
        }
        assert!(private.infer(&[f64::NAN,0.],&mut logits).is_err());
        let (mut manifest,_) = package::affine_example();
        manifest.payload_bytes = bytes.len();
        manifest.digest = digest(bytes);
        for (expected,sample) in manifest.vectors.iter_mut().zip(examples) {
            if bounded {
                expected.logits = expected.logits.map(f32::tanh);
            }
            assert_eq!(expected.features, sample.input.iter().map(|&x| x as f32).collect::<Vec<_>>());
            assert_eq!(expected.logits.len(),sample.output.len());
            for (a,b) in expected.logits.iter().zip(&sample.output) {
                assert!((f64::from(*a)-b).abs() < 1e-6);
            }
        }
        let capture = run(Subject::Learn(Study::Import { manifest:manifest.clone(),payload:bytes.clone() }));
        let artifact = keep(&capture,Product::Policy);
        let program = Prepared::open(&artifact).unwrap();
        for v in &manifest.vectors {
            assert_eq!(program.choose(v.observation).unwrap(),v.choice);
            let mut masked = v.observation;
            masked.mask = [true,false,false];
            assert_eq!(program.choose(masked).unwrap(), Pulse::Pass);
        }
        let mut wrong = examples.clone();
        wrong[0].output[0] += 1.;
        assert!(dispatch(Task::Import(Import::Onnx{bytes:bytes.clone(),examples:wrong})).is_err());
        let mut unknown = bytes.clone();
        let from = unknown.windows(6).position(|w| w == b"MatMul").unwrap();
        unknown[from..from+6].copy_from_slice(b"Custom");
        assert!(dispatch(Task::Import(Import::Onnx{bytes:unknown,examples:examples.clone()})).is_err());
    }
}
