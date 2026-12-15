//! Admission profile for a single f32 row. Reject dynamic dimensions, side
//! inputs, branches and storage references before giving the model to tract.
//! Tract checks the imported model against the golden vectors. The prepared
//! hot path evaluates only this verified subset on stack buffers.
use super::{Golden, Inputs, Manifest, Role, WIDTH, close};
use crate::geist::digest;
use crate::geist::learning::swing::{Observation, Pulse, decode};
use crate::geist::runtime::Motion;
use prost::Message;
use std::collections::{BTreeMap, BTreeSet};
use tract_onnx::pb::{
    GraphProto, ModelProto, NodeProto, OperatorSetIdProto, TensorProto, TensorShapeProto,
    TypeProto, ValueInfoProto, tensor_shape_proto, type_proto,
};
use tract_onnx::prelude::*;

enum Layer {
    MatMul { cols: usize, weights: Vec<f32> },
    Add(Vec<f32>),
    Tanh,
}

pub(super) struct Graph {
    layers: Vec<Layer>,
    inputs: usize,
    pub parameters_bytes: usize,
}

impl Graph {
    pub fn run(&self, input: [f32; 6]) -> Result<[f32; 3], &'static str> {
        let mut x = [0.0; WIDTH];
        let mut y = [0.0; WIDTH];
        let mut n = self.inputs;
        x[..n].copy_from_slice(&input[..n]);
        for layer in &self.layers {
            match layer {
                Layer::MatMul { cols, weights } => {
                    y[..*cols].fill(0.0);
                    for (row, &xi) in weights.chunks_exact(*cols).zip(&x[..n]) {
                        for (value, &w) in y.iter_mut().zip(row) {
                            *value += xi * w;
                        }
                    }
                    std::mem::swap(&mut x, &mut y);
                    n = *cols;
                }
                Layer::Add(values) => {
                    for (xi, bias) in x[..n].iter_mut().zip(values) {
                        *xi += bias;
                    }
                }
                Layer::Tanh => x[..n].iter_mut().for_each(|v| *v = v.tanh()),
            }
            if x[..n].iter().any(|v| !v.is_finite()) {
                return Err("non-finite intermediate tensor");
            }
        }
        Ok([x[0], x[1], x[2]])
    }
}

fn shape(info: &ValueInfoProto, name: &str, width: usize) -> bool {
    let Some(type_proto::Value::TensorType(tensor)) =
        info.r#type.as_ref().and_then(|ty| ty.value.as_ref())
    else {
        return false;
    };
    let Some(shape) = &tensor.shape else {
        return false;
    };
    info.name == name
        && tensor.elem_type == 1
        && shape.dim.len() == 2
        && shape
            .dim
            .iter()
            .zip([1, width as i64])
            .all(|(d, n)| d.value == Some(tensor_shape_proto::dimension::Value::DimValue(n)))
}

fn constant(t: &TensorProto) -> Result<Vec<f32>, String> {
    if t.data_type != 1
        || t.name.is_empty()
        || !(1..=2).contains(&t.dims.len())
        || t.data_location.unwrap_or(0) != 0
        || !t.external_data.is_empty()
        || t.segment.is_some()
        || !t.int32_data.is_empty()
        || !t.int64_data.is_empty()
        || !t.uint64_data.is_empty()
        || !t.double_data.is_empty()
        || !t.string_data.is_empty()
        || t.dims.iter().any(|d| !(1..=WIDTH as i64).contains(d))
    {
        return Err("unsupported tensor or external storage".into());
    }
    let n = t
        .dims
        .iter()
        .try_fold(1_usize, |a, &b| a.checked_mul(b as usize))
        .ok_or("shape overflow")?;
    let values = if t.raw_data.is_empty() && t.float_data.len() == n {
        t.float_data.clone()
    } else if t.float_data.is_empty() && Some(t.raw_data.len()) == n.checked_mul(4) {
        t.raw_data
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]]))
            .collect()
    } else {
        return Err("inconsistent initializer length".into());
    };
    if values.iter().any(|x| !x.is_finite()) {
        return Err("non-finite ONNX initializer".into());
    }
    Ok(values)
}

fn lower(m: &Manifest, model: &ModelProto) -> Result<Graph, String> {
    if !(7..=8).contains(&model.ir_version)
        || model.opset_import.len() != 1
        || model.opset_import[0].version != 13
        || !model.opset_import[0].domain.is_empty()
        || !model.training_info.is_empty()
        || !model.functions.is_empty()
    {
        return Err("expected ONNX IR 7 or 8, default domain opset 13".into());
    }
    let g = model.graph.as_ref().ok_or("missing ONNX graph")?;
    if g.input.len() != 1
        || g.output.len() != 1
        || g.initializer.len() > 32
        || !(1..=32).contains(&g.node.len())
        || !g.sparse_initializer.is_empty()
        || !g.quantization_annotation.is_empty()
        || !g.value_info.is_empty()
        || !shape(&g.input[0], &m.input_name, m.inputs.len())
        || !shape(&g.output[0], &m.output_name, 3)
    {
        return Err("unexpected input, output, dimensions or graph structure".into());
    }
    let mut names = BTreeSet::from([m.input_name.as_str()]);
    let mut constants = BTreeMap::new();
    for t in &g.initializer {
        if !names.insert(t.name.as_str()) {
            return Err("duplicate tensor name".into());
        }
        constants.insert(t.name.as_str(), t);
    }
    let mut graph = Graph {
        layers: Vec::new(),
        inputs: m.inputs.len(),
        parameters_bytes: 0,
    };
    let mut width = graph.inputs;
    let mut current = m.input_name.as_str();
    for node in &g.node {
        if node.output.len() != 1
            || node.output[0].is_empty()
            || !names.insert(&node.output[0])
            || !node.attribute.is_empty()
            || !node.domain.is_empty()
            || node.input.first().map(String::as_str) != Some(current)
        {
            return Err("invalid feed-forward chain".into());
        }
        current = &node.output[0];
        let layer = match node.op_type.as_str() {
            "Tanh" if node.input.len() == 1 => Layer::Tanh,
            "MatMul" | "Add" if node.input.len() == 2 => {
                let t = constants
                    .remove(node.input[1].as_str())
                    .ok_or("missing or reused constant")?;
                let values = constant(t)?;
                graph.parameters_bytes = graph
                    .parameters_bytes
                    .checked_add(values.len() * 4)
                    .filter(|&n| n <= 256 * 1024)
                    .ok_or("ONNX weight budget exceeded")?;
                if node.op_type == "Add" {
                    if t.dims != [width as i64] && t.dims != [1, width as i64] {
                        return Err("unsupported bias broadcast".into());
                    }
                    Layer::Add(values)
                } else {
                    if t.dims.len() != 2 || t.dims[0] != width as i64 {
                        return Err("MatMul dimension mismatch".into());
                    }
                    width = t.dims[1] as usize;
                    Layer::MatMul {
                        cols: width,
                        weights: values,
                    }
                }
            }
            _ => return Err(format!("unsupported ONNX operation {}", node.op_type)),
        };
        graph.layers.push(layer);
    }
    if !constants.is_empty() || width != 3 || current != m.output_name {
        return Err("unexpected output or unused initializer".into());
    }
    Ok(graph)
}

pub(super) fn prepare(m: &Manifest, bytes: &[u8], check_runtime: bool) -> Result<Graph, String> {
    let model = ModelProto::decode(bytes).map_err(|e| e.to_string())?;
    let graph = lower(m, &model)?;
    for (index,v) in m.vectors.iter().enumerate() {
        let scores = graph.run(m.inputs.features(v.observation)?)?;
        let mask = super::model_mask(v.observation.mask, m.clockwise_torque);
        if !close(&scores, &v.logits) || decode(scores, mask)? != v.choice {
            return Err(format!("prepared policy disagrees with golden vector {index}: expected {:?}, got {scores:?}",v.logits));
        }
    }
    if !check_runtime {
        return Ok(graph);
    }
    // Feed tract only the admitted protobuf. Unknown fields never travel
    // across this boundary and no file path is supplied to the loader.
    let mut reader = std::io::Cursor::new(model.encode_to_vec());
    let checked = tract_onnx::onnx()
        .model_for_read(&mut reader)
        .and_then(InferenceModelExt::into_optimized)
        .and_then(IntoRunnable::into_runnable)
        .map_err(|e| e.to_string())?;
    for (index,v) in m.vectors.iter().enumerate() {
        let x = m.inputs.features(v.observation)?;
        let tensor = Tensor::from_shape(&[1, m.inputs.len()], &x[..m.inputs.len()])
            .map_err(|e| e.to_string())?;
        let result = checked
            .run(tvec!(tensor.into()))
            .map_err(|e| e.to_string())?;
        let actual = result
            .first()
            .ok_or("missing ONNX output")?
            .try_as_plain_ram()
            .and_then(|t| t.as_slice::<f32>().map(<[f32]>::to_vec))
            .map_err(|e| e.to_string())?;
        let mask = super::model_mask(v.observation.mask, m.clockwise_torque);
        if !close(&actual, &v.logits)
            || decode([actual[0], actual[1], actual[2]], mask)? != v.choice
        {
            return Err(format!("ONNX runtime disagrees with golden vector {index}: expected {:?}, got {actual:?}",v.logits));
        }
    }
    Ok(graph)
}

fn tensor(name: &str, width: i64) -> ValueInfoProto {
    let shape = TensorShapeProto {
        dim: [1, width]
            .into_iter()
            .map(|n| tensor_shape_proto::Dimension {
                value: Some(tensor_shape_proto::dimension::Value::DimValue(n)),
                ..Default::default()
            })
            .collect(),
    };
    let tensor = type_proto::Tensor {
        elem_type: 1,
        shape: Some(shape),
    };
    ValueInfoProto {
        name: name.into(),
        r#type: Some(TypeProto {
            value: Some(type_proto::Value::TensorType(tensor)),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The contract is a masked categorical decision, never a probability.
/// Bound its three scores by the largest final-layer row sum including
/// bias, since every input to that layer is tanh. One common binary shift
/// preserves all score orderings and ties. This also gives the independent
/// f32 kernels a common output range for the absolute golden tolerance.
fn score_shift(weights:&[f32],bias:&[f32])->Result<(u32,f32),String> {
    let bound=weights.chunks_exact(weights.len()/bias.len()).zip(bias)
        .map(|(row,b)|row.iter().chain([b]).map(|x|f64::from(x.abs())).sum::<f64>())
        .fold(0.,f64::max);
    let mut shift=0;
    let mut scale=1_f32;
    while f64::from(scale)*bound>1. {
        shift+=1;
        scale*=0.5;
        if !scale.is_normal() {
            return Err("Score bound exceeds the categorical export range".into());
        }
    }
    if weights.iter().chain(bias).any(|&v|v*scale/scale!=v) {
        return Err("Categorical export would lose a final-layer coefficient".into());
    }
    Ok((shift,scale))
}

/// ONNX MatMul reads [input, output]. The native actor stores [output,
/// input]. The output name records the conversion for other runtimes.
pub(super) fn dense(network: &super::Network) -> Result<(Manifest, Vec<u8>), String> {
    let inputs = super::schema(network);
    let layers = network.layers()?;
    let (shift,scale)=score_shift(layers[2].0,layers[2].1)?;
    let output_name=format!("decision_logits_div_2_pow_{shift}");
    let mut graph = GraphProto {
        name: "swing".into(),
        input: vec![tensor("observation",inputs.len() as i64)],
        output: vec![tensor(&output_name,3)],
        ..Default::default()
    };
    let mut prior = String::from("observation");
    for (i, (weights, bias)) in layers.into_iter().enumerate() {
        let m = bias.len();
        let n = weights.len() / m;
        let w = format!("weights{i}");
        let b = format!("bias{i}");
        let product = format!("product{i}");
        let last = i + 1 == layers.len();
        let factor = if last { scale } else { 1. };
        let output = if last { output_name.clone() } else { format!("affine{i}") };
        graph.initializer.push(TensorProto {
            name:w.clone(),dims:vec![n as i64,m as i64],data_type:1,
            float_data:(0..weights.len()).map(|j|weights[(j % m) * n + j / m]*factor).collect(),
            ..Default::default()
        });
        graph.initializer.push(TensorProto {
            name:b.clone(),dims:vec![m as i64],data_type:1,float_data:bias.iter().map(|b|b*factor).collect(),
            ..Default::default()
        });
        graph.node.push(NodeProto {
            name:format!("matrix{i}"),op_type:"MatMul".into(),input:vec![prior,w],
            output:vec![product.clone()],..Default::default()
        });
        graph.node.push(NodeProto {
            name:format!("sum{i}"),op_type:"Add".into(),input:vec![product,b],
            output:vec![output.clone()],..Default::default()
        });
        prior = output;
        if !last {
            let hidden = format!("hidden{i}");
            graph.node.push(NodeProto {
                name:format!("activation{i}"),op_type:"Tanh".into(),input:vec![prior],
                output:vec![hidden.clone()],..Default::default()
            });
            prior = hidden;
        }
    }
    let payload = ModelProto {
        ir_version:8,model_version:1,
        opset_import:vec![OperatorSetIdProto {domain:String::new(),version:13}],
        graph:Some(graph),..Default::default()
    }.encode_to_vec();
    let mut vectors=Vec::new();
    for (angle,rate,goal,elapsed_ns,mask) in [
        (0.,0.,10_f64,None,[true;3]),
        (0.1,-0.2,20.,Some(20_000_000),[true;3]),
        (-0.16,0.3,30.,Some(0),[true,false,false]),
    ] {
        let observation=Observation {motion:Motion{angle,rate},target_rad:goal.to_radians(),elapsed_ns,mask};
        let x=observation.features();
        let native=network.scores(x)?;
        let logits=native.map(|v|v*scale);
        if logits.map(|v|v/scale)!=native {
            return Err("Categorical export would lose a golden score".into());
        }
        vectors.push(Golden {observation,features:x[..inputs.len()].to_vec(),
            logits,choice:decode(native,mask)?});
    }
    let manifest=Manifest {
        version:1,payload_bytes:payload.len(),digest:digest(&payload),
        runtime:"tract-onnx-0.23.10/opset13/f32".into(),role:Role::HingeController,
        inputs,input_name:"observation".into(),output_name,
        classes:Pulse::ALL,magnitude_nm:0.5,clockwise_torque:false,
        period_ns:super::swing::PERIOD_NS,max_latency_ns:0,
        reset_each_call:true,pass_on_missing:true,vectors,
    };
    Ok((manifest,payload))
}

/// A standalone ONNX fixture without weights from the internal trainer.
pub fn affine_example() -> (Manifest, Vec<u8>) {
    let graph = GraphProto {
        name: "difference".into(),
        input: vec![tensor("hinge", 2)],
        output: vec![tensor("logits", 3)],
        initializer: vec![TensorProto {
            name: "weights".into(),
            dims: vec![2, 3],
            data_type: 1,
            float_data: vec![0., 1., -1., 0., -1., 1.],
            ..Default::default()
        }],
        node: vec![NodeProto {
            name: "difference".into(),
            op_type: "MatMul".into(),
            input: vec!["hinge".into(), "weights".into()],
            output: vec!["logits".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let payload = ModelProto {
        ir_version: 8,
        model_version: 1,
        opset_import: vec![OperatorSetIdProto {
            domain: String::new(),
            version: 13,
        }],
        graph: Some(graph),
        ..Default::default()
    }
    .encode_to_vec();
    let vectors = [
        (1., 0., [0., 1., -1.], Pulse::Negative),
        (0., 1., [0., -1., 1.], Pulse::Positive),
        (1., 1., [0., 0., 0.], Pulse::Pass),
    ]
    .into_iter()
    .map(|(angle, rate, logits, choice)| Golden {
        observation: Observation {
            motion: Motion { angle, rate },
            target_rad: 0.0,
            elapsed_ns: None,
            mask: [true; 3],
        },
        features: vec![angle as f32, rate as f32],
        logits,
        choice,
    })
    .collect();
    let manifest = Manifest {
        version: 1,
        payload_bytes: payload.len(),
        digest: digest(&payload),
        runtime: "tract-onnx-0.23.10/opset13/f32".into(),
        role: Role::HingeController,
        inputs: Inputs::BottomRadians,
        input_name: "hinge".into(),
        output_name: "logits".into(),
        classes: Pulse::ALL,
        magnitude_nm: 0.5,
        clockwise_torque: false,
        period_ns: 20_000_000,
        max_latency_ns: 0,
        reset_each_call: true,
        pass_on_missing: true,
        vectors,
    };
    (manifest, payload)
}
