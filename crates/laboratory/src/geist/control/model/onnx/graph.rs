use super::{MAX_NODES, ModelProto, OnnxInfo, Requirements, TensorInfo, ops, width};
use crate::geist::control::model::MAX_PARAMETERS;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tract_onnx::pb::{AttributeProto, TensorProto, ValueInfoProto, tensor_shape_proto, type_proto};

pub(super) struct Plan {
    pub info: OnnxInfo,
    pub nodes: Vec<ops::Node>,
    pub outputs: Vec<Value>,
    pub cells: usize,
}

#[derive(Clone)]
pub(super) enum Data {
    Buffer(std::ops::Range<usize>),
    Floats(Arc<[f32]>),
    Dimensions(Arc<[i64]>),
}

#[derive(Clone)]
pub(super) struct Value {
    pub shape: Vec<usize>,
    pub data: Data,
}

impl Value {
    pub fn read<'a>(&'a self, arena: &'a [f32]) -> &'a [f32] {
        match &self.data {
            Data::Buffer(range) => &arena[range.clone()],
            Data::Floats(values) => values,
            // Shape constants are consumed only during lowering.
            Data::Dimensions(_) => &[],
        }
    }
}

pub(super) fn elements(shape: &[usize]) -> Result<usize, String> {
    if shape.len() > 4 {
        return Err("ONNX supports tensors up to rank four".into());
    }
    let mut n = 1_usize;
    for &d in shape {
        n = n
            .checked_mul(width(d)?)
            .filter(|&n| n <= MAX_PARAMETERS)
            .ok_or("ONNX tensor exceeds element limit")?;
    }
    Ok(n)
}

fn name(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > 256 || key.contains(char::is_control) {
        return Err("invalid ONNX tensor name".into());
    }
    Ok(())
}

fn describe(info: &ValueInfoProto) -> Result<TensorInfo, String> {
    name(&info.name)?;
    let Some(type_proto::Value::TensorType(t)) =
        info.r#type.as_ref().and_then(|t| t.value.as_ref())
    else {
        return Err("expected an ONNX tensor".into());
    };
    if t.elem_type != 1 {
        return Err("expected f32 ONNX ports".into());
    }
    let mut shape = Vec::new();
    for dim in &t.shape.as_ref().ok_or("missing ONNX shape")?.dim {
        let Some(tensor_shape_proto::dimension::Value::DimValue(d)) = dim.value.as_ref() else {
            return Err("dynamic ONNX dimensions are unsupported".into());
        };
        shape.push(usize::try_from(*d).map_err(|_| "invalid ONNX dimension")?);
    }
    elements(&shape)?;
    Ok(TensorInfo {
        name: info.name.clone(),
        shape,
    })
}

fn ports(list: &[ValueInfoProto]) -> Result<Vec<TensorInfo>, String> {
    if !(1..=64).contains(&list.len()) {
        return Err("expected 1–64 ONNX tensors per side".into());
    }
    let mut seen = BTreeSet::new();
    let mut total = 0;
    let mut ports = Vec::new();
    for info in list {
        let port = describe(info)?;
        if !seen.insert(&info.name) || (port.shape.len() > 1 && port.shape[0] != 1) {
            return Err("expected distinct ONNX port names and a fixed batch of one".into());
        }
        total = width(total + elements(&port.shape)?)?;
        ports.push(port);
    }
    Ok(ports)
}

fn constant(t: &TensorProto, budget: &mut Requirements) -> Result<Value, String> {
    if t.data_location.unwrap_or(0) != 0
        || !t.external_data.is_empty()
        || t.segment.is_some()
        || !t.int32_data.is_empty()
        || !t.uint64_data.is_empty()
        || !t.double_data.is_empty()
        || !t.string_data.is_empty()
    {
        return Err("ONNX requires embedded numeric constants".into());
    }
    let shape = t
        .dims
        .iter()
        .map(|&d| usize::try_from(d).map_err(|_| "invalid ONNX dimension"))
        .collect::<Result<Vec<_>, _>>()?;
    let n = elements(&shape)?;
    budget.reserve(n, 0, 0)?;
    let data = match t.data_type {
        1 if t.int64_data.is_empty() => {
            let values = if t.raw_data.is_empty() && t.float_data.len() == n {
                t.float_data.clone()
            } else if t.float_data.is_empty() && t.raw_data.len() == n * 4 {
                t.raw_data
                    .chunks_exact(4)
                    .map(|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]]))
                    .collect()
            } else {
                return Err("invalid ONNX float initializer length".into());
            };
            if values.iter().any(|v| !v.is_finite()) {
                return Err("non-finite ONNX initializer".into());
            }
            Data::Floats(values.into())
        }
        7 if t.float_data.is_empty() && shape.len() == 1 && n <= 4 => {
            let dims = if t.raw_data.is_empty() && t.int64_data.len() == n {
                t.int64_data.clone()
            } else if t.int64_data.is_empty() && t.raw_data.len() == n * 8 {
                t.raw_data
                    .chunks_exact(8)
                    .map(|v| i64::from_le_bytes([v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]]))
                    .collect()
            } else {
                return Err("invalid ONNX shape initializer length".into());
            };
            Data::Dimensions(dims.into())
        }
        _ => return Err("only f32 weights and static i64 shape vectors are supported".into()),
    };
    Ok(Value { shape, data })
}

pub(super) fn lower(m: &ModelProto) -> Result<Plan, String> {
    let graph = m.graph.as_ref().ok_or("missing ONNX graph")?;
    if !(1..=MAX_NODES).contains(&graph.node.len())
        || graph.initializer.len() > 512
        || graph.value_info.len() > 1024
        || !graph.sparse_initializer.is_empty()
        || !graph.quantization_annotation.is_empty()
    {
        return Err("unsupported ONNX graph size or initializer format".into());
    }
    let mut info = OnnxInfo {
        inputs: ports(&graph.input)?,
        outputs: ports(&graph.output)?,
        model_version: m.model_version,
        opset: m.opset_import[0].version,
        operators: vec![],
        requirements: Requirements {
            components: 1,
            ..Default::default()
        },
    };
    let mut cells = 0;
    let mut values = BTreeMap::new();
    let mut unused = BTreeSet::new();
    let mut nodes = Vec::new();
    for port in &info.inputs {
        let end = cells + elements(&port.shape)?;
        values.insert(
            port.name.clone(),
            Value {
                shape: port.shape.clone(),
                data: Data::Buffer(cells..end),
            },
        );
        cells = end;
    }
    info.requirements
        .reserve(0, cells, cells * size_of::<f32>())?;
    for t in &graph.initializer {
        name(&t.name)?;
        let value = constant(t, &mut info.requirements)?;
        if values.insert(t.name.clone(), value).is_some() {
            return Err("duplicate ONNX initializer".into());
        }
        unused.insert(t.name.as_str());
    }
    for node in &graph.node {
        if !node.domain.is_empty()
            || node.output.len() != 1
            || node.input.len() > 64
            || node.attribute.len() > 16
            || values.contains_key(&node.output[0])
        {
            return Err(
                "unsupported ONNX node domain, output count or duplicate definition".into(),
            );
        }
        let key = &node.output[0];
        name(key)?;
        info.operators.push(node.op_type.clone());
        if node.op_type == "Constant" {
            let [attr] = node.attribute.as_slice() else {
                return Err("expected Constant value".into());
            };
            let expected = AttributeProto {
                name: "value".into(),
                r#type: 4,
                t: attr.t.clone(),
                doc_string: attr.doc_string.clone(),
                ..Default::default()
            };
            if attr != &expected || !node.input.is_empty() {
                return Err("invalid ONNX Constant".into());
            }
            let v = constant(
                attr.t.as_ref().ok_or("missing constant tensor")?,
                &mut info.requirements,
            )?;
            values.insert(key.clone(), v);
            unused.insert(key.as_str());
            continue;
        }
        let mut args = Vec::new();
        for (i, input) in node.input.iter().enumerate() {
            let value = values
                .get(input)
                .ok_or_else(|| format!("unavailable ONNX input '{input}'"))?;
            let dimensions = matches!(value.data, Data::Dimensions(_));
            if dimensions != (node.op_type == "Reshape" && i == 1) {
                return Err("invalid use of a shape tensor".into());
            }
            unused.remove(input.as_str());
            args.push(value.clone());
        }
        let (op, shape, cost) = ops::lower(node, &args, info.opset)
            .map_err(|error| format!("ONNX {}: {error}", node.op_type))?;
        let size = elements(&shape)?;
        info.requirements
            .reserve(0, cost.saturating_add(size), size * size_of::<f32>())?;
        nodes.push(ops::Node {
            start: cells,
            size,
            args,
            op,
        });
        let end = cells + size;
        values.insert(
            key.clone(),
            Value {
                shape,
                data: Data::Buffer(cells..end),
            },
        );
        cells = end;
    }
    let mut outputs = Vec::new();
    for port in &info.outputs {
        let v = values.get(&port.name).ok_or("missing ONNX output")?;
        if v.shape != port.shape || matches!(v.data, Data::Dimensions(_)) {
            return Err(format!(
                "incorrect declared output shape or type for {}",
                port.name
            ));
        }
        unused.remove(port.name.as_str());
        outputs.push(v.clone());
    }
    if !unused.is_empty() {
        return Err("unused ONNX initializer".into());
    }
    for field in &graph.value_info {
        let port = describe(field)?;
        if values
            .get(&port.name)
            .is_none_or(|v| v.shape != port.shape || matches!(v.data, Data::Dimensions(_)))
        {
            return Err(format!(
                "unexpected intermediate shape or type for {}",
                port.name
            ));
        }
    }
    Ok(Plan {
        info,
        nodes,
        outputs,
        cells,
    })
}
