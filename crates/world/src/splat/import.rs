//! Reading the splat files saved workspaces contain (DECISIONS.md W-40, W-42):
//!
//! - **Gaussian PLY** — the standard 3D Gaussian splatting export: `x y z`, `rot_0..3` (w first),
//!   `scale_0..2` (natural log), `opacity` (logit), `f_dc_0..2` (degree-0 spherical harmonics),
//!   optional `f_rest_*` (higher degrees: ignored) and `visibility`; ASCII or binary of either
//!   byte order; header at most 64 KiB.
//! - **`.gcloud`** — the product's prepared cloud: FlexBuffers of four parallel vectors
//!   (`position_visibility`, `rotation`, `scale_opacity`, `spherical_harmonic` with 48
//!   coefficients, colour channel inner), scales linear, opacity in 0–1, rotation w first.
//!
//! Both are in the product's axes (Y up); the result is converted to the world's (z up).

use super::{Gaussian, y_up_to_z_up};
use crate::math::{Quat, Vec3};
use std::io::BufRead;

/// Largest file accepted (the product's limit).
pub const MAX_FILE_BYTES: u64 = 1 << 30;
/// Largest number of splats accepted.
pub const MAX_SPLATS: usize = 16 << 20;
/// Degree-0 spherical harmonic constant: colour = 0.5 + C0 · f_dc.
pub const SH_C0: f32 = 0.282_094_8;

/// A file that cannot be imported, with the reason shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError(pub String);

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}

fn err<T>(m: impl Into<String>) -> Result<T, ImportError> {
    Err(ImportError(m.into()))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    fn parse(name: &str) -> Option<Scalar> {
        Some(match name {
            "char" | "int8" => Scalar::I8,
            "uchar" | "uint8" => Scalar::U8,
            "short" | "int16" => Scalar::I16,
            "ushort" | "uint16" => Scalar::U16,
            "int" | "int32" => Scalar::I32,
            "uint" | "uint32" => Scalar::U32,
            "float" | "float32" => Scalar::F32,
            "double" | "float64" => Scalar::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Scalar::I8 | Scalar::U8 => 1,
            Scalar::I16 | Scalar::U16 => 2,
            Scalar::F64 => 8,
            _ => 4,
        }
    }

    fn read(self, b: &[u8], big: bool) -> f32 {
        let mut a = [0u8; 8];
        a[..b.len()].copy_from_slice(b);
        if big {
            a[..b.len()].reverse();
        }
        match self {
            Scalar::I8 => a[0] as i8 as f32,
            Scalar::U8 => a[0] as f32,
            Scalar::I16 => i16::from_le_bytes([a[0], a[1]]) as f32,
            Scalar::U16 => u16::from_le_bytes([a[0], a[1]]) as f32,
            Scalar::I32 => i32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f32,
            Scalar::U32 => u32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f32,
            Scalar::F32 => f32::from_le_bytes([a[0], a[1], a[2], a[3]]),
            Scalar::F64 => f64::from_le_bytes(a) as f32,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    X,
    Y,
    Z,
    Rot(usize),
    Scale(usize),
    Opacity,
    Dc(usize),
    Rest(usize),
    Visibility,
    Other,
}

/// Reads a Gaussian PLY.
pub fn read_ply(reader: &mut impl BufRead) -> Result<Vec<Gaussian>, ImportError> {
    let mut line = String::new();
    let mut header_bytes = 0usize;
    let mut next_line = |reader: &mut dyn BufRead, line: &mut String| -> Result<(), ImportError> {
        line.clear();
        let n = reader
            .read_line(line)
            .map_err(|e| ImportError(e.to_string()))?;
        header_bytes += n;
        if n == 0 || header_bytes > 64 * 1024 {
            return err("Truncated or oversized PLY header");
        }
        Ok(())
    };
    next_line(reader, &mut line)?;
    if line.trim() != "ply" {
        return err("Expected a Gaussian PLY file");
    }
    let (mut format, mut count, mut props) = (None, None, Vec::<(Scalar, Field)>::new());
    loop {
        next_line(reader, &mut line)?;
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.as_slice() {
            ["format", v, "1.0"] if format.is_none() => {
                format = Some(match *v {
                    "ascii" => 0,
                    "binary_little_endian" => 1,
                    "binary_big_endian" => 2,
                    _ => return err("Unsupported PLY encoding"),
                })
            }
            ["element", "vertex", n] if count.is_none() => {
                let n: usize = n
                    .parse()
                    .map_err(|_| ImportError("Bad vertex count".into()))?;
                if n == 0 || n > MAX_SPLATS {
                    return err("PLY must contain between 1 and 16,777,216 splats");
                }
                count = Some(n);
            }
            ["property", ty, name] if count.is_some() => {
                let ty = Scalar::parse(ty)
                    .ok_or_else(|| ImportError("Unsupported PLY scalar type".into()))?;
                if props.len() >= 128 {
                    return err("Too many PLY properties");
                }
                let field = match *name {
                    "x" => Field::X,
                    "y" => Field::Y,
                    "z" => Field::Z,
                    "opacity" => Field::Opacity,
                    "visibility" => Field::Visibility,
                    n if n.starts_with("rot_") => n[4..]
                        .parse()
                        .ok()
                        .filter(|&i: &usize| i < 4)
                        .map(Field::Rot)
                        .unwrap_or(Field::Other),
                    n if n.starts_with("scale_") => n[6..]
                        .parse()
                        .ok()
                        .filter(|&i: &usize| i < 3)
                        .map(Field::Scale)
                        .unwrap_or(Field::Other),
                    n if n.starts_with("f_dc_") => n[5..]
                        .parse()
                        .ok()
                        .filter(|&i: &usize| i < 3)
                        .map(Field::Dc)
                        .unwrap_or(Field::Other),
                    n if n.starts_with("f_rest_") => n[7..]
                        .parse()
                        .ok()
                        .filter(|&i: &usize| i < 45)
                        .map(Field::Rest)
                        .unwrap_or(Field::Other),
                    _ => Field::Other,
                };
                props.push((ty, field));
            }
            ["comment" | "obj_info", ..] => {}
            ["end_header"] => break,
            _ => {
                return err(
                    "Expected an uncompressed Gaussian PLY with scalar vertex properties only",
                );
            }
        }
    }
    let format = format.ok_or_else(|| ImportError("Missing PLY format".into()))?;
    let count = count.ok_or_else(|| ImportError("Missing PLY vertices".into()))?;
    let has = |f: Field| props.iter().any(|(_, g)| *g == f);
    for (f, name) in [
        (Field::X, "x"),
        (Field::Y, "y"),
        (Field::Z, "z"),
        (Field::Opacity, "opacity"),
    ] {
        if !has(f) {
            return err(format!("Missing Gaussian PLY property: {name}"));
        }
    }
    for i in 0..4 {
        if !has(Field::Rot(i)) {
            return err(format!("Missing Gaussian PLY property: rot_{i}"));
        }
    }
    for i in 0..3 {
        if !has(Field::Scale(i)) || !has(Field::Dc(i)) {
            return err(format!(
                "Missing Gaussian PLY property: scale_{i} or f_dc_{i}"
            ));
        }
    }
    let rest = props
        .iter()
        .filter(|(_, f)| matches!(f, Field::Rest(_)))
        .count();
    let degree: u8 = match rest {
        0 => 0,
        9 => 1,
        24 => 2,
        45 => 3,
        _ => return err("Supported appearance degrees are 0, 1, 2 and 3"),
    };
    let per = rest / 3;
    let stride: usize = props.iter().map(|(t, _)| t.size()).sum();
    let mut out = Vec::with_capacity(count);
    let mut row = vec![0u8; stride];
    let mut values = vec![0.0f32; props.len()];
    for _ in 0..count {
        if format == 0 {
            line.clear();
            reader
                .read_line(&mut line)
                .map_err(|e| ImportError(e.to_string()))?;
            let mut it = line.split_whitespace();
            for v in values.iter_mut() {
                *v = it
                    .next()
                    .and_then(|t| t.parse().ok())
                    .ok_or_else(|| ImportError("PLY row does not match its properties".into()))?;
            }
        } else {
            reader
                .read_exact(&mut row)
                .map_err(|_| ImportError("Truncated PLY data".into()))?;
            let mut at = 0;
            for (v, (t, _)) in values.iter_mut().zip(&props) {
                *v = t.read(&row[at..at + t.size()], format == 2);
                at += t.size();
            }
        }
        let (mut pos, mut rot, mut scale, mut dc, mut opacity, mut visible) = (
            [0.0f32; 3],
            [0.0f32; 4],
            [0.0f32; 3],
            [0.0f32; 3],
            0.0f32,
            true,
        );
        let mut sh = [0.0f32; super::SH_REST];
        for (v, (_, f)) in values.iter().zip(&props) {
            if !v.is_finite() {
                return err("PLY contains a non-finite value");
            }
            match f {
                Field::X => pos[0] = *v,
                Field::Y => pos[1] = *v,
                Field::Z => pos[2] = *v,
                Field::Rot(i) => rot[*i] = *v,
                Field::Scale(i) => scale[*i] = v.exp(),
                Field::Opacity => opacity = 1.0 / (1.0 + (-v).exp()),
                Field::Dc(i) => dc[*i] = *v,
                Field::Rest(i) if per > 0 => {
                    let (channel, k) = (i / per, i % per);
                    sh[k * 3 + channel] = *v;
                }
                Field::Rest(_) => {}
                Field::Visibility => visible = *v != 0.0,
                Field::Other => {}
            }
        }
        if !visible {
            continue;
        }
        let g = Gaussian {
            pos: Vec3::from_array(pos),
            rot: Quat {
                x: rot[1],
                y: rot[2],
                z: rot[3],
                w: rot[0],
            },
            scale: Vec3::from_array(scale),
            colour: dc.map(|d| (0.5 + SH_C0 * d).clamp(0.0, 1.0)),
            opacity,
            sh: super::ShCoeffs::from_f32(degree, &sh),
        };
        if g.rot.length() == 0.0 {
            return err("PLY contains a zero rotation");
        }
        out.push(y_up_to_z_up(g));
    }
    Ok(out)
}

/// Reads the product's `.gcloud`.
pub fn read_gcloud(bytes: &[u8]) -> Result<Vec<Gaussian>, ImportError> {
    let bad = |e: flexbuffers::ReaderError| ImportError(format!("Not a .gcloud: {e}"));
    let root = flexbuffers::Reader::get_root(bytes).map_err(bad)?;
    let map = root.get_map().map_err(bad)?;
    let vector = |key: &str| -> Result<flexbuffers::VectorReader<&[u8]>, ImportError> {
        map.index(key).map_err(bad)?.get_vector().map_err(bad)
    };
    let pv = vector("position_visibility")?;
    let rot = vector("rotation")?;
    let so = vector("scale_opacity")?;
    let sh = vector("spherical_harmonic")?;
    let n = pv.len();
    if n == 0 || n > MAX_SPLATS || rot.len() != n || so.len() != n || sh.len() != n {
        return err("Cloud arrays must have matching nonzero lengths");
    }
    fn field<'a>(
        v: &flexbuffers::VectorReader<&'a [u8]>,
        i: usize,
        key: &str,
    ) -> Result<flexbuffers::Reader<&'a [u8]>, ImportError> {
        let bad = |e: flexbuffers::ReaderError| ImportError(format!("Not a .gcloud: {e}"));
        v.index(i)
            .map_err(bad)?
            .get_map()
            .map_err(bad)?
            .index(key)
            .map_err(bad)
    }
    let floats = |r: flexbuffers::Reader<&[u8]>, k: usize| -> Result<Vec<f32>, ImportError> {
        let v = r.get_vector().map_err(bad)?;
        if v.len() < k {
            return err("Short vector in .gcloud");
        }
        (0..k)
            .map(|i| v.index(i).map(|x| x.as_f32()).map_err(bad))
            .collect()
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let p = floats(field(&pv, i, "position")?, 3)?;
        let visibility = field(&pv, i, "visibility")?.as_f32();
        let q = floats(field(&rot, i, "rotation")?, 4)?;
        let s = floats(field(&so, i, "scale")?, 3)?;
        let opacity = field(&so, i, "opacity")?.as_f32();
        let c = floats(field(&sh, i, "coefficients")?, 48)?;
        let mut rest = [0.0f32; super::SH_REST];
        rest.copy_from_slice(&c[3..48]);
        if visibility == 0.0 || opacity <= 0.0 {
            continue;
        }
        let g = Gaussian {
            pos: Vec3::new(p[0], p[1], p[2]),
            rot: Quat {
                x: q[1],
                y: q[2],
                z: q[3],
                w: q[0],
            },
            scale: Vec3::new(s[0], s[1], s[2]),
            colour: [
                (0.5 + SH_C0 * c[0]).clamp(0.0, 1.0),
                (0.5 + SH_C0 * c[1]).clamp(0.0, 1.0),
                (0.5 + SH_C0 * c[2]).clamp(0.0, 1.0),
            ],
            opacity: opacity.clamp(0.0, 1.0),
            sh: super::ShCoeffs::from_f32(3, &rest),
        };
        if g.is_valid() {
            out.push(y_up_to_z_up(g));
        }
    }
    Ok(out)
}

/// Reads either format by its extension (`.ply`, `.gcloud`).
pub fn read_file(path: &std::path::Path) -> Result<Vec<Gaussian>, ImportError> {
    let meta = std::fs::metadata(path).map_err(|e| ImportError(e.to_string()))?;
    if meta.len() > MAX_FILE_BYTES {
        return err("Splat files are limited to 1 GiB");
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "ply" => {
            let f = std::fs::File::open(path).map_err(|e| ImportError(e.to_string()))?;
            read_ply(&mut std::io::BufReader::new(f))
        }
        "gcloud" => read_gcloud(&std::fs::read(path).map_err(|e| ImportError(e.to_string()))?),
        _ => err("Choose a .ply or .gcloud splat file"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ply_binary(n: usize) -> Vec<u8> {
        let mut out = format!(
            "ply\nformat binary_little_endian 1.0\ncomment test\nelement vertex {n}\nproperty float x\nproperty float y\nproperty float z\nproperty float nx\nproperty float f_dc_0\nproperty float f_dc_1\nproperty float f_dc_2\nproperty float opacity\nproperty float scale_0\nproperty float scale_1\nproperty float scale_2\nproperty float rot_0\nproperty float rot_1\nproperty float rot_2\nproperty float rot_3\nend_header\n"
        )
        .into_bytes();
        for i in 0..n {
            let v = [
                i as f32,
                2.0,
                3.0,
                0.0,
                0.0,
                1.0,
                -1.0,
                0.0,
                0.5f32.ln(),
                1.0f32.ln(),
                2.0f32.ln(),
                1.0,
                0.0,
                0.0,
                0.0,
            ];
            for x in v {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        out
    }

    #[test]
    fn binary_ply_reads_into_world_axes() {
        let bytes = ply_binary(10);
        let g = read_ply(&mut &bytes[..]).unwrap();
        assert_eq!(g.len(), 10);
        let s = g[3];
        assert_eq!(s.pos, Vec3::new(3.0, 3.0, 2.0));
        assert!(
            (s.scale.x - 0.5).abs() < 1e-6
                && (s.scale.y - 2.0).abs() < 1e-5
                && (s.scale.z - 1.0).abs() < 1e-6
        );
        assert!((s.opacity - 0.5).abs() < 1e-6);
        assert!((s.colour[0] - 0.5).abs() < 1e-6 && s.colour[1] > 0.5 && s.colour[2] < 0.5);
        assert_eq!(
            s.rot,
            Quat {
                x: -0.0,
                y: -0.0,
                z: -0.0,
                w: 1.0
            }
        );
    }

    #[test]
    fn degree_one_colour_reads_from_f_rest() {
        let mut text = String::from(
            "ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nproperty float f_dc_0\nproperty float f_dc_1\nproperty float f_dc_2\n",
        );
        for i in 0..9 {
            text.push_str(&format!("property float f_rest_{i}\n"));
        }
        text.push_str("property float opacity\nproperty float scale_0\nproperty float scale_1\nproperty float scale_2\nproperty float rot_0\nproperty float rot_1\nproperty float rot_2\nproperty float rot_3\nend_header\n");
        text.push_str("0 0 0 0 0 0 0.1 0.2 0.3 0 0 0 0 0 0.6 0 0 0 0 1 0 0 0\n");
        let g = read_ply(&mut text.as_bytes()).unwrap();
        assert_eq!(g[0].sh.degree, 1);
        assert!(
            (g[0].sh.get(0) - 0.1).abs() < 0.01
                && (g[0].sh.get(3) - 0.2).abs() < 0.01
                && (g[0].sh.get(6) - 0.3).abs() < 0.01
        );
        assert!((g[0].sh.get(8) - 0.6).abs() < 0.01);
        assert_eq!(g[0].sh.get(1), 0.0);
    }

    #[test]
    fn ascii_ply_and_refusals() {
        let text = "ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nproperty float f_dc_0\nproperty float f_dc_1\nproperty float f_dc_2\nproperty float opacity\nproperty float scale_0\nproperty float scale_1\nproperty float scale_2\nproperty float rot_0\nproperty float rot_1\nproperty float rot_2\nproperty float rot_3\nend_header\n1 2 3 0 0 0 4 0 0 0 1 0 0 0\n";
        let g = read_ply(&mut text.as_bytes()).unwrap();
        assert_eq!(g[0].pos, Vec3::new(1.0, 3.0, 2.0));
        assert!(g[0].opacity > 0.98);
        let missing = text.replace("property float opacity\n", "");
        assert!(
            read_ply(&mut missing.as_bytes())
                .unwrap_err()
                .0
                .contains("opacity")
        );
        assert!(read_ply(&mut "not a ply\n".as_bytes()).is_err());
        let faces = text.replace("end_header", "element face 1\nend_header");
        assert!(read_ply(&mut faces.as_bytes()).is_err());
    }

    #[test]
    fn gcloud_reads_the_products_layout() {
        let mut b = flexbuffers::Builder::default();
        {
            let mut m = b.start_map();
            {
                let mut v = m.start_vector("position_visibility");
                for i in 0..3 {
                    let mut e = v.start_map();
                    {
                        let mut p = e.start_vector("position");
                        p.push(i as f32);
                        p.push(10.0f32);
                        p.push(20.0f32);
                    }
                    e.push("visibility", if i == 2 { 0.0f32 } else { 1.0f32 });
                }
            }
            {
                let mut v = m.start_vector("rotation");
                for _ in 0..3 {
                    let mut e = v.start_map();
                    let mut r = e.start_vector("rotation");
                    for x in [1.0f32, 0.0, 0.0, 0.0] {
                        r.push(x);
                    }
                }
            }
            {
                let mut v = m.start_vector("scale_opacity");
                for _ in 0..3 {
                    let mut e = v.start_map();
                    {
                        let mut s = e.start_vector("scale");
                        for x in [1.0f32, 2.0, 3.0] {
                            s.push(x);
                        }
                    }
                    e.push("opacity", 0.75f32);
                }
            }
            {
                let mut v = m.start_vector("spherical_harmonic");
                for _ in 0..3 {
                    let mut e = v.start_map();
                    let mut c = e.start_vector("coefficients");
                    for k in 0..48 {
                        c.push(if k < 3 { 1.0f32 } else { 0.0 });
                    }
                }
            }
        }
        let g = read_gcloud(b.view()).unwrap();
        assert_eq!(g.len(), 2, "invisible splats are dropped");
        assert_eq!(g[1].pos, Vec3::new(1.0, 20.0, 10.0));
        assert_eq!(g[1].scale, Vec3::new(1.0, 3.0, 2.0));
        assert!((g[1].opacity - 0.75).abs() < 1e-6);
        assert!((g[1].colour[0] - (0.5 + SH_C0)).abs() < 1e-6);
        assert!(read_gcloud(b"garbage").is_err());
    }
}
