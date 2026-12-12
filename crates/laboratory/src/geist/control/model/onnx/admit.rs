//! Bound protobuf structure before allocating repeated messages. A file cap
//! alone would still permit millions of two-byte empty nodes or attributes.

use super::{MAX_NODES, MAX_ONNX, ModelProto};
use prost::Message;
use prost::encoding::{DecodeContext, WireType, decode_key, decode_varint, skip_field};

#[derive(Clone, Copy)]
enum Kind {
    Model,
    Graph,
    Node,
    Attribute,
    Tensor,
    Port,
    PortType,
    TensorType,
    Shape,
}

fn scan(mut bytes: &[u8], kind: Kind, fields: &mut usize) -> Result<(), String> {
    use Kind::*;
    let mut nodes = 0;
    let mut graphs = 0;
    let mut dimensions = 0;
    while !bytes.is_empty() {
        let (tag, wire) = decode_key(&mut bytes).map_err(|e| e.to_string())?;
        if !matches!((kind, tag, wire), (Tensor, 4, WireType::ThirtyTwoBit)) {
            *fields = fields
                .checked_sub(1)
                .ok_or("ONNX metadata exceeds the field budget")?;
        }
        let child = match (kind, tag) {
            (Model, 7) => {
                graphs += 1;
                if graphs > 1 {
                    return Err("expected one ONNX graph".into());
                }
                Some(Graph)
            }
            (Graph, 1) => {
                nodes += 1;
                if nodes > MAX_NODES {
                    return Err("ONNX exceeds the node budget".into());
                }
                Some(Node)
            }
            (Graph, 5) | (Attribute, 5) => Some(Tensor),
            (Graph, 11..=13) => Some(Port),
            (Port, 2) => Some(PortType),
            (PortType, 1) => Some(TensorType),
            (TensorType, 2) => Some(Shape),
            (Shape, 1) => {
                dimensions += 1;
                if dimensions > 4 {
                    return Err("ONNX rank exceeds four".into());
                }
                None
            }
            (Node, 5) => Some(Attribute),
            (Model, 20 | 25)
            | (Graph, 14 | 15)
            | (Attribute, 6 | 10 | 11 | 14 | 15 | 22 | 23)
            | (Tensor, 3 | 5 | 6 | 10 | 11 | 13) => {
                return Err(
                    "ONNX requires embedded numeric constants and no subgraphs or functions".into(),
                );
            }
            _ => None,
        };
        if matches!(wire, WireType::StartGroup | WireType::EndGroup) {
            return Err("unsupported ONNX group".into());
        }
        if wire == WireType::LengthDelimited {
            let n = decode_varint(&mut bytes).map_err(|e| e.to_string())?;
            if n > bytes.len() as u64 {
                return Err("truncated ONNX field".into());
            }
            let (part, tail) = bytes.split_at(n as usize);
            bytes = tail;
            if let Some(child) = child {
                scan(part, child, fields)?;
            } else if part.len() > 4096 && !matches!((kind, tag), (Tensor, 4 | 9)) {
                return Err("oversized ONNX metadata field".into());
            }
        } else {
            skip_field(wire, tag, &mut bytes, DecodeContext::default())
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(super) fn decode(bytes: &[u8]) -> Result<ModelProto, String> {
    if bytes.is_empty() || bytes.len() > MAX_ONNX {
        return Err("ONNX input must fit in 5 MiB".into());
    }
    let mut fields = 32 * 1024;
    scan(bytes, Kind::Model, &mut fields)?;
    let m = ModelProto::decode(bytes).map_err(|e| e.to_string())?;
    if !(7..=10).contains(&m.ir_version)
        || m.opset_import.len() != 1
        || !m.opset_import[0].domain.is_empty()
        || !(13..=21).contains(&m.opset_import[0].version)
        || !m.training_info.is_empty()
        || !m.functions.is_empty()
    {
        return Err("expected ONNX IR 7–10 and default-domain opset 13–21".into());
    }
    Ok(m)
}
