//! Batch-one NCHW kernels. These run directly against the prepared arena,
//! without materializing an im2col matrix or allocating per image.

use super::graph::{Value, elements};
use super::ops::Attrs;

pub(super) enum Kernel {
    Normalize {
        channels: usize,
        pixels: usize,
        epsilon: f32,
    },
    Window(Window),
}

#[derive(Clone, Copy)]
enum Filter {
    Conv { groups: usize },
    Mean { include_pad: bool },
    Max,
}

pub(super) struct Window {
    filter: Filter,
    channels: usize,
    rows: usize,
    cols: usize,
    out_channels: usize,
    out_rows: usize,
    out_cols: usize,
    h: usize,
    w: usize,
    dy: usize,
    dx: usize,
    top: usize,
    left: usize,
}

fn window_output(
    input: usize,
    size: usize,
    stride: usize,
    before: usize,
    after: usize,
) -> Result<usize, String> {
    if size == 0
        || size > 4096
        || before >= size
        || after >= size
        || !(1..=4096).contains(&stride)
        || input + before + after < size
    {
        return Err("invalid spatial kernel, stride or padding".into());
    }
    Ok((input + before + after - size) / stride + 1)
}

pub(super) fn lower(
    name: &str,
    args: &[Value],
    attr: &mut Attrs<'_>,
    opset: i64,
) -> Result<(Kernel, Vec<usize>, usize), String> {
    let shape = &args[0].shape;
    if name == "BatchNormalization" {
        if shape.len() < 2 || shape[0] != 1 || args[1..].iter().any(|a| a.shape != [shape[1]]) {
            return Err("expected one scale, bias, mean and variance per channel".into());
        }
        if opset >= 14 && attr.integer("training_mode", 0)? != 0 {
            return Err("training-mode normalization is unsupported".into());
        }
        attr.float("momentum", 0.9)?;
        let epsilon = attr.float("epsilon", 1e-5)?;
        if epsilon <= 0. {
            return Err("normalization needs a positive epsilon".into());
        }
        let kernel = Kernel::Normalize {
            channels: shape[1],
            pixels: elements(&shape[2..])?,
            epsilon,
        };
        return Ok((kernel, shape.clone(), elements(shape)? * 6));
    }
    let &[1, channels, rows, cols] = shape.as_slice() else {
        return Err("expected a fixed batch-one NCHW tensor".into());
    };
    let (filter, out_channels, default_kernel) = match name {
        "Conv" => {
            let &[outputs, depth, h, w] = args[1].shape.as_slice() else {
                return Err("expected rank-four convolution weights".into());
            };
            let groups =
                usize::try_from(attr.integer("group", 1)?).map_err(|_| "bad group count")?;
            if groups == 0
                || !channels.is_multiple_of(groups)
                || !outputs.is_multiple_of(groups)
                || depth != channels / groups
                || args.get(2).is_some_and(|a| a.shape != [outputs])
            {
                return Err("incompatible grouped convolution dimensions".into());
            }
            (Filter::Conv { groups }, outputs, vec![h, w])
        }
        "MaxPool" => {
            if attr.integer("storage_order", 0)? != 0 {
                return Err("expected row-major pooling".into());
            }
            (Filter::Max, channels, vec![])
        }
        "AveragePool" => {
            let flag = attr.integer("count_include_pad", 0)?;
            if !matches!(flag, 0 | 1) {
                return Err("invalid pooling flag".into());
            }
            (
                Filter::Mean {
                    include_pad: flag == 1,
                },
                channels,
                vec![],
            )
        }
        _ => (
            Filter::Mean { include_pad: false },
            channels,
            vec![rows, cols],
        ),
    };
    let (kernel, strides, pads) = if name == "GlobalAveragePool" {
        (default_kernel.clone(), vec![1, 1], vec![0; 4])
    } else {
        if name != "Conv" && attr.integer("ceil_mode", 0)? != 0 {
            return Err("ceil-mode pooling is unsupported".into());
        }
        if (name != "AveragePool" || opset >= 19) && attr.list("dilations", &[1, 1])? != [1, 1] {
            return Err("dilated filters are unsupported".into());
        }
        (
            attr.list("kernel_shape", &default_kernel)?,
            attr.list("strides", &[1, 1])?,
            attr.list("pads", &[0; 4])?,
        )
    };
    if !default_kernel.is_empty() && kernel != default_kernel {
        return Err("filter shape disagrees with weights".into());
    }
    let (&[h, w], &[dy, dx], &[top, left, bottom, right]) =
        (kernel.as_slice(), strides.as_slice(), pads.as_slice())
    else {
        return Err("expected 2D kernel, strides and pads".into());
    };
    let out_rows = window_output(rows, h, dy, top, bottom)?;
    let out_cols = window_output(cols, w, dx, left, right)?;
    let dims = vec![1, out_channels, out_rows, out_cols];
    let depth = match filter {
        Filter::Conv { groups } => channels / groups,
        _ => 1,
    };
    let cost = elements(&dims)?.saturating_mul(h * w).saturating_mul(depth);
    let kernel = Window {
        filter,
        channels,
        rows,
        cols,
        out_channels,
        out_rows,
        out_cols,
        h,
        w,
        dy,
        dx,
        top,
        left,
    };
    Ok((Kernel::Window(kernel), dims, cost))
}

impl Kernel {
    pub fn run(&self, args: &[Value], used: &[f32], out: &mut [f32]) {
        let x = args[0].read(used);
        match *self {
            Self::Normalize {
                channels,
                pixels,
                epsilon,
            } => {
                let scale = args[1].read(used);
                let bias = args[2].read(used);
                let mean = args[3].read(used);
                let variance = args[4].read(used);
                for channel in 0..channels {
                    let gain = scale[channel] / (variance[channel] + epsilon).sqrt();
                    let first = channel * pixels;
                    for i in first..first + pixels {
                        out[i] = gain * (x[i] - mean[channel]) + bias[channel];
                    }
                }
            }
            Self::Window(ref window) => window.run(args, used, out),
        }
    }
}

impl Window {
    fn run(&self, args: &[Value], used: &[f32], out: &mut [f32]) {
        let x = args[0].read(used);
        let weights = args.get(1).map(|a| a.read(used));
        let biases = args.get(2).map(|a| a.read(used));
        let groups = match self.filter {
            Filter::Conv { groups } => groups,
            _ => self.channels,
        };
        let depth = self.channels / groups;
        let mut pos = 0;
        for c in 0..self.out_channels {
            let first = (c / (self.out_channels / groups)) * depth;
            for row in 0..self.out_rows {
                for col in 0..self.out_cols {
                    let mut sum = match self.filter {
                        Filter::Max => f32::NEG_INFINITY,
                        _ => biases.map_or(0., |b| b[c]),
                    };
                    let mut count = 0;
                    for d in 0..depth {
                        for j in 0..self.h {
                            let y = (row * self.dy + j).wrapping_sub(self.top);
                            if y >= self.rows {
                                continue;
                            }
                            for i in 0..self.w {
                                let col_x = (col * self.dx + i).wrapping_sub(self.left);
                                if col_x >= self.cols {
                                    continue;
                                }
                                let value = x[((first + d) * self.rows + y) * self.cols + col_x];
                                if let Some(w) = weights {
                                    let weight = w[((c * depth + d) * self.h + j) * self.w + i];
                                    sum += value * weight;
                                } else if matches!(self.filter, Filter::Max) {
                                    sum = sum.max(value);
                                } else {
                                    sum += value;
                                    count += 1;
                                }
                            }
                        }
                    }
                    if let Filter::Mean { include_pad } = self.filter {
                        sum /= if include_pad { self.h * self.w } else { count } as f32;
                    }
                    out[pos] = sum;
                    pos += 1;
                }
            }
        }
    }
}
