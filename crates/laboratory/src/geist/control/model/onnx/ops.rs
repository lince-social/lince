use super::graph::{Data, Value, elements};
use super::spatial;
use std::collections::BTreeMap;
use tract_onnx::pb::{AttributeProto, NodeProto};

/// Consume all attributes exactly once. A newer runtime default must never
/// silently change the result of the checked execution path.
pub(super) struct Attrs<'a>(BTreeMap<&'a str, &'a AttributeProto>);

impl<'a> Attrs<'a> {
    fn new(node: &'a NodeProto) -> Result<Self, String> {
        let mut attrs = BTreeMap::new();
        for a in &node.attribute {
            let mut expected = AttributeProto {
                name: a.name.clone(),
                doc_string: a.doc_string.clone(),
                r#type: a.r#type,
                ..Default::default()
            };
            match a.r#type {
                1 if a.f.is_finite() => expected.f = a.f,
                2 => expected.i = a.i,
                7 if a.ints.len() <= 4 => expected.ints = a.ints.clone(),
                _ => return Err(format!("unsupported attribute '{}'", a.name)),
            }
            if *a != expected || attrs.insert(a.name.as_str(), a).is_some() {
                return Err("malformed or duplicate attribute".into());
            }
        }
        Ok(Self(attrs))
    }

    pub fn integer(&mut self, key: &str, default: i64) -> Result<i64, String> {
        match self.0.remove(key) {
            None => Ok(default),
            Some(a) if a.r#type == 2 => Ok(a.i),
            _ => Err(format!("expected integer {key}")),
        }
    }

    pub fn float(&mut self, key: &str, default: f32) -> Result<f32, String> {
        match self.0.remove(key) {
            None => Ok(default),
            Some(a) if a.r#type == 1 => Ok(a.f),
            _ => Err(format!("expected float {key}")),
        }
    }

    pub fn list(&mut self, key: &str, default: &[usize]) -> Result<Vec<usize>, String> {
        match self.0.remove(key) {
            None => Ok(default.to_vec()),
            Some(a) if a.r#type == 7 => a
                .ints
                .iter()
                .map(|&n| usize::try_from(n).map_err(|_| format!("expected nonnegative {key}")))
                .collect(),
            _ => Err(format!("expected integer list {key}")),
        }
    }
}

pub(super) struct Node {
    pub op: Op,
    pub args: Vec<Value>,
    pub start: usize,
    pub size: usize,
}

pub(super) enum Op {
    Copy,
    Unary(fn(f32) -> f32),
    Leaky(f32),
    Elu(f32),
    Binary {
        f: fn(f32, f32) -> f32,
        a: Index,
        b: Index,
    },
    Gemm {
        rows: usize,
        cols: usize,
        inner: usize,
        transposed: bool,
        alpha: f32,
        beta: f32,
    },
    Softmax {
        width: usize,
        log: bool,
    },
    Concat {
        outer: usize,
    },
    Transpose(Index),
    Spatial(spatial::Kernel),
}

/// Precompute the map from an output element to its source. Equal shapes
/// and scalar/row broadcasts need no multidimensional indexing.
pub(super) enum Index {
    Identity,
    Repeat(usize),
    Strides(Vec<(usize, usize)>),
}

impl Index {
    fn broadcast(source: &[usize], target: &[usize]) -> Self {
        if source == target {
            return Self::Identity;
        }
        if target.ends_with(source) {
            return Self::Repeat(source.iter().product());
        }
        let mut stride = 1;
        let mut indices = Vec::new();
        for (&dim, &size) in target.iter().rev().zip(source.iter().rev()) {
            indices.push((dim, if size == 1 { 0 } else { stride }));
            stride *= size;
        }
        Self::Strides(indices)
    }

    #[inline]
    fn get(&self, mut i: usize) -> usize {
        match self {
            Self::Identity => i,
            Self::Repeat(n) => i % n,
            Self::Strides(indices) => {
                let mut pos = 0;
                for &(dim, stride) in indices {
                    pos += (i % dim) * stride;
                    i /= dim;
                }
                pos
            }
        }
    }
}

impl Node {
    pub fn run(&self, arena: &mut [f32]) -> Result<(), String> {
        let (used, tail) = arena.split_at_mut(self.start);
        let out = &mut tail[..self.size];
        let x = self.args[0].read(used);
        match &self.op {
            Op::Copy => out.copy_from_slice(x),
            Op::Unary(f) => {
                for (y, &v) in out.iter_mut().zip(x) {
                    *y = f(v);
                }
            }
            Op::Leaky(alpha) => {
                for (y, &v) in out.iter_mut().zip(x) {
                    *y = if v >= 0. { v } else { alpha * v };
                }
            }
            Op::Elu(alpha) => {
                for (y, &v) in out.iter_mut().zip(x) {
                    *y = if v >= 0. { v } else { alpha * v.exp_m1() };
                }
            }
            Op::Binary { f, a, b } => {
                let z = self.args[1].read(used);
                for (i, y) in out.iter_mut().enumerate() {
                    *y = f(x[a.get(i)], z[b.get(i)]);
                }
            }
            Op::Gemm {
                rows,
                cols,
                inner,
                transposed,
                alpha,
                beta,
            } => {
                let (rows, cols, inner) = (*rows, *cols, *inner);
                let matrix = self.args[1].read(used);
                let bias = self.args.get(2).map(|v| v.read(used));
                for row in 0..rows {
                    let xs = &x[row * inner..(row + 1) * inner];
                    let ys = &mut out[row * cols..(row + 1) * cols];
                    if *transposed {
                        for (y, w) in ys.iter_mut().zip(matrix.chunks_exact(inner)) {
                            *y = xs.iter().zip(w).map(|(a, b)| a * b).sum::<f32>();
                        }
                    } else {
                        ys.fill(0.);
                        for (&a, w) in xs.iter().zip(matrix.chunks_exact(cols)) {
                            for (y, &weight) in ys.iter_mut().zip(w) {
                                *y += a * weight;
                            }
                        }
                    }
                    for (col, y) in ys.iter_mut().enumerate() {
                        *y *= alpha;
                        if let Some(b) = bias {
                            *y += beta * b[(row * cols + col) % b.len()];
                        }
                    }
                }
            }
            Op::Softmax { width, log } => {
                for (xs, ys) in x.chunks_exact(*width).zip(out.chunks_exact_mut(*width)) {
                    let max = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    let mut sum = 0.;
                    for (y, &v) in ys.iter_mut().zip(xs) {
                        *y = (v - max).exp();
                        sum += *y;
                    }
                    if *log {
                        let offset = sum.ln();
                        for (y, &v) in ys.iter_mut().zip(xs) {
                            *y = v - max - offset;
                        }
                    } else {
                        for y in ys {
                            *y /= sum;
                        }
                    }
                }
            }
            Op::Concat { outer } => {
                let mut start = 0;
                for i in 0..*outer {
                    for arg in &self.args {
                        let xs = arg.read(used);
                        let width = xs.len() / outer;
                        out[start..start + width].copy_from_slice(&xs[i * width..(i + 1) * width]);
                        start += width;
                    }
                }
            }
            Op::Transpose(index) => {
                for (i, y) in out.iter_mut().enumerate() {
                    *y = x[index.get(i)];
                }
            }
            Op::Spatial(kernel) => kernel.run(&self.args, used, out),
        }
        if out.iter().any(|v| !v.is_finite()) {
            return Err("non-finite ONNX intermediate tensor".into());
        }
        Ok(())
    }
}

fn axis(i: i64, rank: usize, allow_end: bool) -> Result<usize, String> {
    let n = rank as i64;
    if i < -n || i > n || (!allow_end && i == n) {
        return Err("axis out of range".into());
    }
    Ok(if i < 0 { n + i } else { i } as usize)
}

fn broadcast(a: &[usize], b: &[usize]) -> Result<Vec<usize>, String> {
    let mut shape = if a.len() >= b.len() {
        a.to_vec()
    } else {
        b.to_vec()
    };
    for ((&x, &y), dim) in a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .zip(shape.iter_mut().rev())
    {
        if x != y && x != 1 && y != 1 {
            return Err("incompatible broadcast dimensions".into());
        }
        *dim = x.max(y);
    }
    Ok(shape)
}

fn reshape(shape: &[usize], dims: &Data) -> Result<Vec<usize>, String> {
    let Data::Dimensions(dims) = dims else {
        return Err("expected a static reshape".into());
    };
    let mut inferred = None;
    let mut result = Vec::new();
    for (i, &d) in dims.iter().enumerate() {
        result.push(match d {
            -1 if inferred.is_none() => {
                inferred = Some(i);
                1
            }
            0 => *shape.get(i).ok_or("reshape index out of range")?,
            n => usize::try_from(n).map_err(|_| "bad reshape dimension")?,
        });
    }
    let count = elements(shape)?;
    if let Some(i) = inferred {
        result[i] = count / elements(&result)?;
    }
    if elements(&result)? != count {
        return Err("reshape changes tensor size".into());
    }
    Ok(result)
}

fn transpose(shape: &[usize], attr: &mut Attrs<'_>) -> Result<(Op, Vec<usize>), String> {
    let default = (0..shape.len()).rev().collect::<Vec<_>>();
    let perm = attr.list("perm", &default)?;
    let mut sorted = perm.clone();
    sorted.sort_unstable();
    if !sorted.into_iter().eq(0..shape.len()) {
        return Err("invalid permutation".into());
    }
    let dims = perm.iter().map(|&i| shape[i]).collect();
    let strides = perm
        .iter()
        .rev()
        .map(|&i| (shape[i], shape[i + 1..].iter().product()))
        .collect();
    Ok((Op::Transpose(Index::Strides(strides)), dims))
}

fn gemm(
    args: &[Value],
    attr: &mut Attrs<'_>,
    gemm: bool,
) -> Result<(Op, Vec<usize>, usize), String> {
    let (transposed, alpha, beta) = if gemm {
        let trans = attr.integer("transB", 0)?;
        if !matches!(trans, 0 | 1) || attr.integer("transA", 0)? != 0 {
            return Err("unsupported Gemm transpose".into());
        }
        (
            trans == 1,
            attr.float("alpha", 1.)?,
            attr.float("beta", 1.)?,
        )
    } else {
        (false, 1., 1.)
    };
    let a = args[0].shape.as_slice();
    let b = args[1].shape.as_slice();
    let (rows, inner) = match a {
        [m, k] => (*m, *k),
        [k] if !gemm => (1, *k),
        _ => return Err("expected a matrix or row".into()),
    };
    let (k, cols) = match b {
        [n, k] if transposed => (*k, *n),
        [k, n] => (*k, *n),
        [k] if !gemm => (*k, 1),
        _ => return Err("expected a matrix or column".into()),
    };
    if inner != k {
        return Err("matrix dimensions do not align".into());
    }
    if let Some(c) = args.get(2) {
        let shape = &c.shape;
        if !(shape.is_empty()
            || shape == &[1]
            || shape == &[1, 1]
            || shape == &[cols]
            || shape == &[1, cols]
            || shape == &[rows, cols])
        {
            return Err("incompatible bias".into());
        }
    }
    let mut dims = Vec::new();
    if a.len() == 2 {
        dims.push(rows);
    }
    if b.len() == 2 {
        dims.push(cols);
    }
    let work = elements(&dims)?.saturating_mul(inner + 2);
    Ok((
        Op::Gemm {
            rows,
            cols,
            inner,
            transposed,
            alpha,
            beta,
        },
        dims,
        work,
    ))
}

pub(super) fn lower(
    node: &NodeProto,
    args: &[Value],
    opset: i64,
) -> Result<(Op, Vec<usize>, usize), String> {
    let mut attr = Attrs::new(node)?;
    let mut shape = args.first().ok_or("missing input")?.shape.clone();
    let n = elements(&shape)?;
    let mut cost = n;
    let op = match (node.op_type.as_str(), args.len()) {
        ("Identity", 1) => Op::Copy,
        ("Relu", 1) => Op::Unary(|v| v.max(0.)),
        ("LeakyRelu", 1) => Op::Leaky(attr.float("alpha", 0.01)?),
        ("Elu", 1) => Op::Elu(attr.float("alpha", 1.)?),
        ("Tanh", 1) => Op::Unary(f32::tanh),
        ("Sigmoid", 1) => Op::Unary(|v| {
            let e = (-v.abs()).exp();
            if v >= 0. { 1. / (1. + e) } else { e / (1. + e) }
        }),
        ("Softplus", 1) => Op::Unary(|v| v.max(0.) + (-v.abs()).exp().ln_1p()),
        ("Softsign", 1) => Op::Unary(|v| v / (1. + v.abs())),
        ("Neg", 1) => Op::Unary(|v| -v),
        ("Abs", 1) => Op::Unary(f32::abs),
        ("Floor", 1) => Op::Unary(f32::floor),
        ("Ceil", 1) => Op::Unary(f32::ceil),
        ("Cos", 1) => Op::Unary(f32::cos),
        ("Sin", 1) => Op::Unary(f32::sin),
        ("Exp", 1) => Op::Unary(f32::exp),
        ("Log", 1) => Op::Unary(f32::ln),
        ("Sqrt", 1) => Op::Unary(f32::sqrt),
        ("Reciprocal", 1) => Op::Unary(f32::recip),
        ("Softmax" | "LogSoftmax", 1) => {
            let i = axis(attr.integer("axis", -1)?, shape.len(), false)?;
            if i + 1 != shape.len() {
                return Err("expected softmax on the last axis".into());
            }
            cost = n * 5;
            Op::Softmax {
                width: shape[i],
                log: node.op_type == "LogSoftmax",
            }
        }
        ("Add" | "Sub" | "Mul" | "Div" | "Min" | "Max" | "Pow", 2) => {
            let b = &args[1].shape;
            let target = broadcast(&shape, b)?;
            let op = Op::Binary {
                f: match node.op_type.as_str() {
                    "Add" => |a, b| a + b,
                    "Sub" => |a, b| a - b,
                    "Mul" => |a, b| a * b,
                    "Div" => |a, b| a / b,
                    "Min" => f32::min,
                    "Max" => f32::max,
                    _ => f32::powf,
                },
                a: Index::broadcast(&shape, &target),
                b: Index::broadcast(b, &target),
            };
            shape = target;
            cost = elements(&shape)?;
            op
        }
        ("Gemm", 2 | 3) | ("MatMul", 2) => {
            let (op, dims, work) = gemm(args, &mut attr, node.op_type == "Gemm")?;
            shape = dims;
            cost = work;
            op
        }
        ("Flatten", 1) => {
            let i = axis(attr.integer("axis", 1)?, shape.len(), true)?;
            shape = vec![elements(&shape[..i])?, elements(&shape[i..])?];
            Op::Copy
        }
        ("Reshape", 2) => {
            if opset >= 14 && attr.integer("allowzero", 0)? != 0 {
                return Err("empty axes are unsupported".into());
            }
            shape = reshape(&shape, &args[1].data)?;
            Op::Copy
        }
        ("Transpose", 1) => {
            let (op, dims) = transpose(&shape, &mut attr)?;
            shape = dims;
            op
        }
        ("Concat", _) => {
            let i = axis(attr.integer("axis", i64::MAX)?, shape.len(), false)?;
            for arg in &args[1..] {
                if arg.shape.len() != shape.len()
                    || arg.shape[..i] != shape[..i]
                    || arg.shape[i + 1..] != shape[i + 1..]
                {
                    return Err("incompatible concatenation".into());
                }
                shape[i] += arg.shape[i];
            }
            cost = elements(&shape)?;
            Op::Concat {
                outer: elements(&shape[..i])?,
            }
        }
        ("Conv", 2 | 3)
        | ("MaxPool" | "AveragePool" | "GlobalAveragePool", 1)
        | ("BatchNormalization", 5) => {
            let (kernel, dims, work) = spatial::lower(&node.op_type, args, &mut attr, opset)?;
            shape = dims;
            cost = work;
            Op::Spatial(kernel)
        }
        _ => return Err("unsupported operator or arity".into()),
    };
    if let Some((key, _)) = attr.0.first_key_value() {
        return Err(format!("unsupported attribute '{key}'"));
    }
    Ok((op, shape, cost))
}
