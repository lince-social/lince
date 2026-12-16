use super::*;
use crate::geist::learning::{karma, network, package, swing};
use prost::Message;
use tract_onnx::pb::{
    AttributeProto, GraphProto, ModelProto, NodeProto, OperatorSetIdProto, TensorProto,
    TensorShapeProto, TypeProto, ValueInfoProto, tensor_shape_proto, type_proto,
};

fn evaluate(policy: &Model, inputs: &[f64]) -> Vec<f64> {
    let mut vm = policy.prepare().unwrap();
    let mut out = vec![0.; vm.shape().1];
    vm.infer(inputs, &mut out).unwrap();
    out
}

#[test]
fn expressions_are_typed_lazy_and_bounded() {
    let m = Model::rule(
        "if(x0 != 0 && 1/x0 > 2, sqrt(x0), 3), true || log(0) > 0, -2^2, 2^3^2, .5e-1",
        1,
        5,
    )
    .unwrap();
    assert_eq!(evaluate(&m, &[0.]), [3., 1., -4., 512., 0.05]);
    assert_eq!(evaluate(&m, &[0.25])[0], 0.5);
    for text in [
        "if(x0,1,0)",
        "x0 + true",
        "if(false,1,false)",
        "x0, x0",
        "m256",
        "x1",
        "x0 = 1; x0",
        "m0 = 1",
        "1e400",
        "NaN",
        "tan()",
        "run(x0)",
        "log(x0, 1)",
        "x0 && false",
        "x0 < 1 < 2",
        "(",
        "x0; x0",
        "1 + # comment",
        "µ",
    ] {
        assert!(Model::rule(text, 1, 1).is_err(), "{text}");
    }
    assert!(Model::rule(&format!("{}1{}", "(".repeat(80), ")".repeat(80)), 1, 1).is_err());
    assert!(Model::rule("x0", 0, 1).is_err());
    assert!(Model::rule("x0", MAX_WIDTH + 1, 1).is_err());
    assert!(Model::rule("x0", 1, 0).is_err());
}

#[test]
fn state_is_instance_local_and_rule_failure_is_atomic() {
    let m = Model::rule("m0 = m0 + 1; m1 = m0 > 1; m0, m1, clamp(1/x0, -1, 1)", 1, 3).unwrap();
    let mut vm = m.prepare().unwrap();
    let mut out = [0.; 3];
    vm.infer(&[1.], &mut out).unwrap();
    assert_eq!(out, [1., 0., 1.]);
    let mut second = vm.fork();
    vm.infer(&[2.], &mut out).unwrap();
    assert_eq!(out, [2., 1., 0.5]);
    vm.rollback();
    vm.rollback();
    assert_eq!(vm.state(), &[1., 0.]);
    assert!(vm.infer(&[0.], &mut out).is_err());
    assert_eq!(out, [2., 1., 0.5]);
    assert_eq!(vm.state(), &[1., 0.]);
    assert!(vm.infer(&[f64::NAN], &mut out).is_err());
    assert!(vm.infer(&[0., 1.], &mut out).is_err());
    assert!(vm.infer(&[1.], &mut [1.]).is_err());
    assert_eq!(second.state(), &[0., 0.]);
    second.restore(vm.state()).unwrap();
    assert!(second.restore(&[f64::INFINITY, 0.]).is_err());
    assert!(second.restore(&[3.]).is_err());
    vm.reset();
    second.infer(&[-1.], &mut out).unwrap();
    assert_eq!(out, [2., 1., -1.]);
    assert_eq!(vm.state(), &[0., 0.]);
}

#[test]
fn composition_preserves_order_and_rolls_back_across_children() {
    let parallel = Model::parallel(vec![
        Model::rule("m0 = m0 + 1; m0", 1, 1).unwrap(),
        Model::rule("m0 = m0 + x0; m0", 1, 1).unwrap(),
    ])
    .unwrap();
    let choice = Model::select(
        Model::rule("x0 > 1", 2, 1).unwrap(),
        Model::rule("m0 = m0 + 1; m0 / x1", 2, 1).unwrap(),
        Model::rule("m0 = m0 + 10; m0", 2, 1).unwrap(),
    )
    .unwrap();
    let chain = Model::chain(vec![parallel, choice]).unwrap();
    let mut vm = Model::open(&chain.bytes().unwrap())
        .unwrap()
        .prepare()
        .unwrap();
    let mut y = [0.];
    vm.infer(&[2.], &mut y).unwrap();
    assert_eq!(y, [10.]);
    assert_eq!(vm.state(), &[1., 2., 0., 10.]);
    assert!(vm.infer(&[-2.], &mut y).is_err());
    assert_eq!(vm.state(), &[1., 2., 0., 10.]);
    vm.infer(&[2.], &mut y).unwrap();
    assert_eq!(y, [0.25]);
    assert_eq!(vm.state(), &[2., 4., 1., 10.]);
    vm.rollback();
    assert_eq!(vm.state(), &[1., 2., 0., 10.]);
}

#[test]
fn compositions_share_a_depth_and_memory_budget() {
    let identity = Model::rule("x0", 1, 1).unwrap();
    let wide = Model::rule("x0, x0", 1, 2).unwrap();
    assert!(Model::chain(vec![wide, identity.clone()]).is_err());
    let memory = Model::rule("m255", 1, 1).unwrap();
    assert!(Model::parallel(vec![memory; 17]).is_err());
    let mut nested = identity.clone();
    for _ in 1..MAX_DEPTH {
        nested = Model::chain(vec![identity.clone(), nested]).unwrap();
    }
    assert!(Model::chain(vec![identity, nested]).is_err());
}

#[test]
fn retained_inputs_fit_four_levels_and_charge_the_shared_work_budget() {
    let step = Model::rule("x0 + 1, x1 + 2, x2 + 3", 3, 3).unwrap();
    let mut chain = step.clone();
    for _ in 1..4 {
        chain = Model::chain(vec![step.clone(), chain]).unwrap();
    }
    let plain = chain.prepare().unwrap().requirements();
    let wired = chain.with_retained_inputs(&[0, 2]).unwrap();
    let bytes = wired.bytes().unwrap();
    let restored = Model::open(&bytes).unwrap();
    assert_eq!(restored.bytes().unwrap(), bytes);
    let mut vm = restored.prepare().unwrap();
    assert_eq!(vm.requirements().components, plain.components);
    assert!(vm.requirements().work >= plain.work + 2);
    let mut budget = Requirements {
        work: MAX_WORK - plain.work,
        ..Default::default()
    };
    assert!(restored.compile(1, &mut budget).is_err());
    let mut out = [0.; 3];
    vm.infer(&[1., 2., 3.], &mut out).unwrap();
    assert_eq!(out, [1., 10., 3.]);
    vm.infer(&[4., 5., -0.], &mut out).unwrap();
    assert_eq!(out, [4., 13., -0.]);
    assert!(out[2].is_sign_negative());
    assert!(Model::chain(vec![step, restored]).is_err());
}

#[test]
fn retained_inputs_are_canonical_and_bounded_on_both_sides_of_the_wire() {
    let rule = Model::rule("x1, x0", 2, 2).unwrap();
    assert_eq!(
        serde_json::to_string(&rule).unwrap(),
        r#"{"version":1,"body":{"rule":{"inputs":2,"outputs":2,"text":"x1, x0"}}}"#
    );
    let wired = rule.clone().with_retained_inputs(&[1]).unwrap();
    let again = wired.clone().with_retained_inputs(&[1]).unwrap();
    assert_eq!(wired.bytes().unwrap(), again.bytes().unwrap());
    assert!(wired.with_retained_inputs(&[0]).is_err());
    for bad in [&[0, 0][..], &[1, 0], &[2]] {
        assert!(rule.clone().with_retained_inputs(bad).is_err());
        let mut raw = serde_json::to_value(&rule).unwrap();
        raw["retained_inputs"] = serde_json::json!(bad);
        if let Ok(decoded) = serde_json::from_value::<Model>(raw) {
            assert!(decoded.prepare().is_err());
            assert!(decoded.bytes().is_err());
        }
    }
    for model in [Model::rule("x0, x0", 1, 2), Model::rule("x1", 2, 1)] {
        assert!(model.unwrap().with_retained_inputs(&[1]).is_err());
    }
    let mut raw = serde_json::to_value(&rule).unwrap();
    for bad in [
        serde_json::json!([-1]),
        serde_json::json!(vec![0; MAX_WIDTH + 1]),
    ] {
        raw["retained_inputs"] = bad;
        assert!(serde_json::from_value::<Model>(raw.clone()).is_err());
    }
}

#[test]
fn retained_inputs_cannot_mask_failed_inference_or_expose_unwired_backends() {
    let rule = Model::rule("m0 = m0 + 1; 1/x0, m0", 1, 2)
        .unwrap()
        .with_retained_inputs(&[0])
        .unwrap();
    assert!(rule.rule_text().is_none());
    let mut vm = rule.prepare().unwrap();
    let mut out = [0.; 2];
    vm.infer(&[2.], &mut out).unwrap();
    assert_eq!(out, [2., 1.]);
    assert!(vm.infer(&[0.], &mut out).is_err());
    assert_eq!(out, [2., 1.]);
    assert_eq!(vm.state(), &[1.]);
    let dense = Model::dense(vec![1, 1], vec![vec![2.]], vec![vec![0.]])
        .unwrap()
        .with_retained_inputs(&[0])
        .unwrap();
    assert!(dense.dense_parts().is_none());
    assert!(
        dense
            .prepare()
            .unwrap()
            .infer(&[f64::MAX], &mut out[..1])
            .is_err()
    );
    assert_eq!(out, [2., 1.]);
}

#[test]
fn retained_inputs_on_a_chain_use_the_projected_encoder_row() {
    let projection = Model::rule("x2, x0", 3, 2).unwrap();
    let step = Model::rule("x0 + 1, x1 + 1", 2, 2).unwrap();
    let encoder = Model::chain(vec![step.clone(), step])
        .unwrap()
        .with_retained_inputs(&[0])
        .unwrap();
    let projected = Model::prepend_projection(projection, encoder).unwrap();
    assert_eq!(evaluate(&projected, &[3., 5., 7.]), [7., 5.]);
}

#[test]
fn dense_layout_and_finiteness_are_checked_before_execution() {
    let dense = Model::dense(
        vec![2, 2, 1],
        vec![vec![1., 2., 3., -2.], vec![0.5, 2.]],
        vec![vec![-4., 1.], vec![1.]],
    )
    .unwrap();
    assert_eq!(evaluate(&dense, &[1., 2.]), [1. + 0.5 * 1_f64.tanh()]);
    assert!(Model::dense(vec![1, 1], vec![vec![1., 2.]], vec![vec![0.]]).is_err());
    assert!(Model::dense(vec![1, usize::MAX], vec![vec![]], vec![vec![]]).is_err());
    assert!(Model::dense(vec![1, 1], vec![vec![f64::NAN]], vec![vec![0.]]).is_err());
    assert!(
        dense
            .prepare()
            .unwrap()
            .infer(&[f64::MAX; 2], &mut [0.])
            .is_err()
    );
    let mut json: serde_json::Value = serde_json::from_slice(&dense.bytes().unwrap()).unwrap();
    json["model"]["body"]["dense"]["biases"][1][0] = serde_json::json!(2.);
    assert!(Model::open(&serde_json::to_vec(&json).unwrap()).is_err());
    assert!(
        serde_json::from_str::<Model>(
            r#"{"version":1,"body":{"rule":{"inputs":1,"outputs":1,"text":"x0","extra":0}}}"#
        )
        .is_err()
    );
}

#[test]
fn old_policy_encoders_and_discrete_pass_survive_repackaging() {
    let rule = karma::Controller::new(1.6, 0.4, true).unwrap();
    let wind = Model::legacy(package::export_rule(rule.rule()).unwrap()).unwrap();
    assert_eq!(wind.shape().unwrap(), (3, 1));
    assert_eq!(evaluate(&wind, &[0.1, 0.2, 0.05]), [-0.29]);
    let net = network::Network::new(network::Schema::WithAvailability, 8);
    let swing = Model::legacy(package::export_network(&net, 8, false, 2).unwrap()).unwrap();
    assert_eq!(swing.shape().unwrap(), (5, 2));
    assert_eq!(swing.period_ns().unwrap(), Some(swing::PERIOD_NS));
    assert_eq!(evaluate(&swing, &[0.1, -0.2, 0.3, 0.5, 0.]), [0., 0.]);
}

#[test]
fn independent_onnx_import_checks_both_runtimes_and_saved_examples() {
    let (_, raw) = package::affine_example();
    let examples = vec![
        Example {
            input: vec![1., 0.],
            output: vec![0., 1., -1.],
        },
        Example {
            input: vec![0., 1.],
            output: vec![0., -1., 1.],
        },
        Example {
            input: vec![1., 1.],
            output: vec![0., 0., 0.],
        },
    ];
    let m = Model::onnx_checked(raw.clone(), 2, 3, examples).unwrap();
    let mut loaded = Model::open(&m.bytes().unwrap()).unwrap();
    assert_eq!(evaluate(&loaded, &[2., 4.]), [0., -2., 2.]);
    assert!(
        loaded
            .prepare()
            .unwrap()
            .infer(&[f64::MAX, 1.], &mut [0.; 3])
            .is_err()
    );
    if let Body::Onnx { examples, .. } = &mut loaded.body {
        examples[0].output[1] = 0.;
    }
    assert!(loaded.prepare().is_err());
    assert!(Model::onnx(raw, 2, 1).is_err());
}

fn tensor(name: &str, dims: &[i64]) -> ValueInfoProto {
    ValueInfoProto {
        name: name.into(),
        r#type: Some(TypeProto {
            value: Some(type_proto::Value::TensorType(type_proto::Tensor {
                elem_type: 1,
                shape: Some(TensorShapeProto {
                    dim: dims
                        .iter()
                        .map(|&n| tensor_shape_proto::Dimension {
                            value: Some(tensor_shape_proto::dimension::Value::DimValue(n)),
                            ..Default::default()
                        })
                        .collect(),
                }),
            })),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn node(op: &str, inputs: &[&str], output: &str) -> NodeProto {
    NodeProto {
        op_type: op.into(),
        name: output.into(),
        input: inputs.iter().map(|&s| s.to_owned()).collect(),
        output: vec![output.to_owned()],
        ..Default::default()
    }
}

fn image_model() -> ModelProto {
    let mut pool = node("MaxPool", &["filtered"], "peak");
    pool.attribute.push(AttributeProto {
        name: "kernel_shape".into(),
        r#type: 7,
        ints: vec![2, 2],
        ..Default::default()
    });
    ModelProto {
        ir_version: 8,
        opset_import: vec![OperatorSetIdProto {
            domain: String::new(),
            version: 13,
        }],
        graph: Some(GraphProto {
            name: "image-summary".into(),
            input: vec![tensor("image", &[1, 1, 2, 2]), tensor("shift", &[1, 1])],
            output: vec![tensor("result", &[1, 1]), tensor("minimum", &[1, 1])],
            initializer: vec![TensorProto {
                name: "gain".into(),
                dims: vec![1; 4],
                data_type: 1,
                raw_data: 2_f32.to_le_bytes().to_vec(),
                ..Default::default()
            }],
            node: vec![
                node("Conv", &["image", "gain"], "filtered"),
                pool,
                node("Flatten", &["peak"], "row"),
                node("Add", &["row", "shift"], "result"),
                node("Min", &["row", "shift"], "minimum"),
            ],
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn named_onnx_ports_flatten_in_graph_order_including_branches() {
    let raw = image_model().encode_to_vec();
    let info = Model::inspect_onnx(&raw).unwrap();
    assert_eq!(info.shape(), (5, 2));
    assert_eq!(info.inputs[0].shape, [1, 1, 2, 2]);
    assert_eq!(info.outputs[1].name, "minimum");
    let m = Model::onnx(raw, 5, 2).unwrap();
    assert_eq!(evaluate(&m, &[1., 3., 5., 2., -4.]), [6., -4.]);
}

#[test]
fn reject_dynamic_dimensions_embedded_code_and_external_storage_before_loading() {
    for change in 0..7 {
        let mut model = image_model();
        let graph = model.graph.as_mut().unwrap();
        match change {
            0 => graph.initializer[0].data_location = Some(1),
            1 => graph.input[0] = tensor("image", &[1, 1, 0, 1]),
            2 => graph.node[0].op_type = "Custom".into(),
            3 => graph.node[0].attribute.push(AttributeProto {
                g: Some(GraphProto::default()),
                ..Default::default()
            }),
            4 => graph.node[0].input[0] = "filtered".into(),
            5 => graph.initializer[0].dims[0] = i64::MAX,
            _ => graph.output[0] = tensor("result", &[1, 2]),
        }
        assert!(
            Model::inspect_onnx(&model.encode_to_vec()).is_err(),
            "case {change}"
        );
    }
}
