//! A mesh effect's stages as one GPU program (the Stage's DR-117; gated: `mesh-motion`): the
//! user's `generate_vertex`, `deform_vertex` and colour at a point, the engine's rules around them
//! as [`super::build`] applies them, and the engine's entry points — so that a mesh that moves
//! with the time is drawn again by the GPU with only its time changed, never built again on the
//! CPU.
//!
//! **The recipe** ([`recipe`]) is a text that names everything a mesh is made from — its shape,
//! its stages' texts, their inputs as constants, what it is drawn for — and that any thread can
//! turn into the program ([`program`]): the Program writes it, the Stage's workers make it into a
//! pipeline. Two targets:
//!
//! | Target | Entry points | What the GPU does each time it draws |
//! | --- | --- | --- |
//! | [`Target::Picture`] | `lince_mesh_vs`, `lince_mesh_fs` | every triangle of the mesh, its corners evaluated by the stages at the time, seen by the CPU picture's camera (a perspective one at `eye`, looking at the mesh's centre, the vertical up), nearest first by a depth test, in its colour stage's colours encoded for the picture (an effect image of the Stage's) |
//! | [`Target::Body`] | `lince_mesh_cs` | every vertex of the mesh evaluated at the time and written as the World's arena vertex ([`crate::gpu::Vertex`], 28 bytes) into a storage buffer, as [`super::mesh_data`] makes it |
//!
//! The time is the program's only immediate (`LinceMesh`, 16 bytes: the seconds, then padding);
//! every other input is a constant of the text. A recipe whose stages do not read the time, or
//! whose motion is not allowed, gives a program that never reads it ([`Program::uses_time`]).
//!
//! **What runs on the GPU** passes the effects' rules first: no loop in any function, no entry
//! point or resource of the user's, at most [`MAX_FUNCTIONS`] functions, and a bound on what one
//! vertex evaluates ([`MAX_VERTEX_OPS`]) — so a draw's cost is known before it runs. A recipe
//! that does not pass, or whose stages do not fit in one module (two texts naming one thing, a
//! signature the engine cannot call on the GPU), is refused, and the Program draws that mesh on
//! the CPU as before ([`super::Prepared`]).
//!
//! **Not the CPU's geometry exactly:** a shape's triangles are not wound again after a
//! deformation (the picture draws both sides; a body keeps the winding of its first build), and
//! the GPU's `sin`, `pow` and rounding are its own. Everything else — the shape's vertices, the
//! limits on a deformed or generated vertex, a result that is no number, the colours, the arena's
//! transform and encodings — is the CPU's rule, written again here.

use super::super::{
    Diagnostic, MAX_FUNCTIONS, MAX_LINES, MAX_OPS, MAX_SOURCE_BYTES, block_ops, callees, unemitted,
};
use super::{
    FACE_CELLS, Inputs, MAX_VERTICES, PLANE_CELLS, Recipe, SECTORS, STACKS, Shape, displacement,
};
use naga::{Function, Module, ScalarKind, TypeInner};

/// The first line of a recipe.
pub const MARK: &str = "// lince mesh program 1\n";
/// The picture's entry points and the body's.
pub const PICTURE_VERTEX: &str = "lince_mesh_vs";
pub const PICTURE_FRAGMENT: &str = "lince_mesh_fs";
pub const BODY_COMPUTE: &str = "lince_mesh_cs";
/// Invocations of a body's workgroup.
pub const BODY_GROUP: u32 = 64;
/// Words of one arena vertex the body writes (`Vertex`: position, normal, uv, colour).
pub const BODY_WORDS: u32 = 7;
/// What one vertex may evaluate at most in all its stages (each stage is within [`MAX_OPS`]).
pub const MAX_VERTEX_OPS: u32 = 3 * MAX_OPS;
/// The engine's own expressions around the stages, per vertex, at most (counted generously).
const ENGINE_OPS: u32 = 192;
/// A picture's fragment: its interpolated colour written.
const FRAGMENT_OPS: u32 = 8;
/// The pixels a tile of an effect image counts as at least on the devices known (`TileCost::
/// min_px`): a picture's per-pixel bound spreads its vertices' work over them.
const TILE_LEAST_PX: u64 = 8_192;
/// The most expressions a body evaluates in one draw (its vertices × each one's bound): 0.2 ms at
/// the slowest clock calibrated.
const BODY_MOST_OPS: u64 = 16_000_000;

/// What a mesh is drawn for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// A picture of it through a perspective camera at `eye` (mesh units) looking at the mesh's
    /// centre with +y up ([`look`]), `focal` its clip units per unit of a point's lateral offset
    /// over its distance, across and down (`1 / tan(fov / 2)`, across divided by the aspect).
    /// Its near plane is at [`NEAR`].
    Picture { eye: [f32; 3], focal: [f32; 2] },
    /// Its vertices as the World's arena holds them, for an item's body in 3D.
    Body,
}

/// A program made of a recipe: its WGSL (the user's texts, then the engine's), what it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub wgsl: String,
    pub target: Target,
    /// A picture: the vertices one draw takes (three per triangle, unindexed). A body: the mesh's
    /// vertices, one invocation each (the CPU mesh's own count and order).
    pub vertices: u32,
    /// What one vertex evaluates at most, all stages and the engine's part.
    pub vertex_ops: u32,
    /// A picture's bound per pixel of a tile (`effect::tile_px`): its fragment, and its vertices'
    /// work spread over the least pixels a tile counts as.
    pub ops_bound: u32,
    /// Whether it reads its time: a stage that may read it, with motion allowed.
    pub uses_time: bool,
}

/// A picture camera's near plane, mesh units (Bevy's default, the old preview's camera).
pub const NEAR: f32 = 0.1;

/// The camera at `eye` looking at the origin with +y up: its right, up and forward directions
/// (right-handed, as Bevy's `looking_at`; an eye on the vertical axis looks along -z's up).
pub fn look(eye: [f32; 3]) -> [[f32; 3]; 3] {
    let norm = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 1.0e-12 {
            [v[0] / l, v[1] / l, v[2] / l]
        } else {
            [0.0, 0.0, -1.0]
        }
    };
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let f = norm([-eye[0], -eye[1], -eye[2]]);
    let mut r = cross(f, [0.0, 1.0, 0.0]);
    if (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]) < 1.0e-12 {
        r = [1.0, 0.0, 0.0];
    }
    let r = norm(r);
    [r, cross(r, f), f]
}

/// Whether `text` is a recipe.
pub fn is_recipe(text: &str) -> bool {
    text.starts_with(MARK)
}

/// The cube a mesh of `recipe` stays in: half its side (0.5 and the displacement limit), as
/// [`super::build`] gives it.
pub fn extent(recipe: &Recipe<'_>) -> f32 {
    0.5 + recipe.deform.map_or(0.0, |(_, max)| displacement(max))
}

/// A float as the recipe and the WGSL write it: Rust's shortest exact form, a decimal point or an
/// exponent always (a value that is no number is 0).
fn float(v: f32) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:?}");
    if s.contains(['.', 'e']) {
        s
    } else {
        format!("{s}.0")
    }
}

fn shape_name(s: Shape) -> &'static str {
    match s {
        Shape::Sphere => "sphere",
        Shape::Plane => "plane",
        Shape::Cuboid => "cuboid",
    }
}

/// The recipe of `recipe` with `inputs` (their time is not kept: the GPU gives it) drawn for
/// `target`: its header, then each distinct text once — the stages' and the declarations of the
/// prelude no stage makes itself — by its length in bytes.
pub fn recipe(recipe: &Recipe<'_>, inputs: &Inputs, target: Target) -> String {
    fn index<'a>(t: &'a str, texts: &mut Vec<&'a str>) -> usize {
        match texts.iter().position(|x| *x == t) {
            Some(i) => i,
            None => {
                texts.push(t);
                texts.len() - 1
            }
        }
    }
    let mut texts: Vec<&str> = Vec::new();
    let mut out = String::from(MARK);
    out.push_str(&format!("// shape {}\n", shape_name(recipe.shape)));
    let mut users: Vec<&str> = Vec::new();
    if let Some((text, count)) = recipe.generate {
        out.push_str(&format!(
            "// generate {count} {}\n",
            index(text, &mut texts)
        ));
        users.push(text);
    }
    if let Some((text, max)) = recipe.deform {
        out.push_str(&format!(
            "// deform {} {}\n",
            float(max),
            index(text, &mut texts)
        ));
        users.push(text);
    }
    if let Some(text) = recipe.shade {
        out.push_str(&format!("// shade {}\n", index(text, &mut texts)));
        users.push(text);
    }
    for (marker, declaration) in recipe.prelude {
        if !users.iter().any(|t| t.contains(marker)) {
            index(declaration, &mut texts);
        }
    }
    match target {
        Target::Picture { eye, focal } => out.push_str(&format!(
            "// picture {} {} {} {} {}\n",
            float(eye[0]),
            float(eye[1]),
            float(eye[2]),
            float(focal[0]),
            float(focal[1])
        )),
        Target::Body => out.push_str("// body\n"),
    }
    let opt = |v: Option<f32>| v.map_or("-".to_string(), float);
    out.push_str(&format!(
        "// inputs {} {} {} {} {} {}",
        float(inputs.size[0]),
        float(inputs.size[1]),
        opt(inputs.quantity),
        inputs.task_state,
        opt(inputs.progress),
        u32::from(inputs.motion)
    ));
    for v in inputs.numeric {
        out.push_str(&format!(" {}", float(v)));
    }
    for p in inputs.numeric_present {
        out.push_str(&format!(" {p}"));
    }
    out.push('\n');
    out.push_str(&format!("// texts {}\n", texts.len()));
    for t in texts {
        out.push_str(&format!("// text {}\n{t}\n", t.len()));
    }
    out
}

/// A recipe read back.
struct Parsed<'a> {
    shape: Shape,
    generate: Option<(u32, usize)>,
    deform: Option<(f32, usize)>,
    shade: Option<usize>,
    target: Target,
    inputs: Inputs,
    texts: Vec<&'a str>,
}

fn plain(message: impl Into<String>) -> Vec<Diagnostic> {
    vec![Diagnostic::plain(message)]
}

/// The next header line of `rest`, after its `// `.
fn next_line<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let end = rest.find('\n')?;
    let l = &rest[..end];
    *rest = &rest[end + 1..];
    l.strip_prefix("// ")
}

/// `text` read as a recipe; `None` for anything that is not one exactly.
fn parse(text: &str) -> Option<Parsed<'_>> {
    let mut rest = text.strip_prefix(MARK)?;
    let num = |s: Option<&str>| -> Option<f32> { s?.parse::<f32>().ok().filter(|v| v.is_finite()) };
    let mut p = Parsed {
        shape: Shape::Sphere,
        generate: None,
        deform: None,
        shade: None,
        target: Target::Body,
        inputs: Inputs::default(),
        texts: Vec::new(),
    };
    let count = loop {
        let l = next_line(&mut rest)?;
        let mut w = l.split(' ');
        match w.next()? {
            "shape" => {
                p.shape = match w.next()? {
                    "sphere" => Shape::Sphere,
                    "plane" => Shape::Plane,
                    "cuboid" => Shape::Cuboid,
                    _ => return None,
                }
            }
            "generate" => p.generate = Some((w.next()?.parse().ok()?, w.next()?.parse().ok()?)),
            "deform" => p.deform = Some((num(w.next())?, w.next()?.parse().ok()?)),
            "shade" => p.shade = Some(w.next()?.parse().ok()?),
            "picture" => {
                p.target = Target::Picture {
                    eye: [num(w.next())?, num(w.next())?, num(w.next())?],
                    focal: [num(w.next())?, num(w.next())?],
                }
            }
            "body" => p.target = Target::Body,
            "inputs" => {
                let i = &mut p.inputs;
                i.size = [num(w.next())?, num(w.next())?];
                i.quantity = match w.next()? {
                    "-" => None,
                    v => Some(v.parse::<f32>().ok().filter(|v| v.is_finite())?),
                };
                i.task_state = w.next()?.parse().ok()?;
                i.progress = match w.next()? {
                    "-" => None,
                    v => Some(v.parse::<f32>().ok().filter(|v| v.is_finite())?),
                };
                i.motion = w.next()? == "1";
                for n in i.numeric.iter_mut() {
                    *n = num(w.next())?;
                }
                for p in i.numeric_present.iter_mut() {
                    *p = w.next()?.parse().ok()?;
                }
            }
            "texts" => break w.next()?.parse::<usize>().ok()?,
            _ => return None,
        }
        if w.next().is_some() {
            return None;
        }
    };
    if count > 8 {
        return None;
    }
    for _ in 0..count {
        let len: usize = next_line(&mut rest)?.strip_prefix("text ")?.parse().ok()?;
        let t = rest.get(..len)?;
        rest = rest.get(len..)?.strip_prefix('\n')?;
        p.texts.push(t);
    }
    let named = |i: usize| i < p.texts.len();
    (rest.is_empty()
        && p.generate.is_none_or(|g| named(g.1))
        && p.deform.is_none_or(|d| named(d.1))
        && p.shade.is_none_or(named))
    .then_some(p)
}

/// How the engine gives one argument of a stage, by its type (the CPU's rule, `arguments`).
fn argument(
    module: &Module,
    ty: naga::Handle<naga::Type>,
    unsigned: &mut u32,
    v: &str,
) -> Result<String, String> {
    let t = &module.types[ty];
    Ok(match &t.inner {
        TypeInner::Scalar(s) if s.kind == ScalarKind::Uint => {
            *unsigned += 1;
            match unsigned {
                1 => "lince_index".to_string(),
                2 => "lince_count".to_string(),
                _ => "0u".to_string(),
            }
        }
        TypeInner::Scalar(s) if s.kind == ScalarKind::Float => "lince_time()".to_string(),
        TypeInner::Vector { size, scalar }
            if scalar.kind == ScalarKind::Float && *size as u8 == 2 =>
        {
            format!("{v}.uv")
        }
        TypeInner::Vector { size, scalar }
            if scalar.kind == ScalarKind::Float && *size as u8 == 3 =>
        {
            format!("{v}.position")
        }
        TypeInner::Struct { members, .. } => match (t.name.as_deref(), members.len()) {
            (Some("ShaderInputs"), _) => "lince_inputs()".to_string(),
            (Some("MeshVertex"), 3) => format!("MeshVertex({v}.position, {v}.normal, {v}.uv)"),
            (Some("MeshPoint"), 4) => {
                format!("MeshPoint({v}.position, {v}.position, {v}.normal, {v}.uv)")
            }
            (name, _) => {
                return Err(format!(
                    "an argument of type `{}` is not one the engine gives",
                    name.unwrap_or("?")
                ));
            }
        },
        _ => return Err("an argument of a type the engine does not give".to_string()),
    })
}

/// A call of `f` (named `name`) on vertex variable `v`.
fn call(module: &Module, f: &Function, name: &str, v: &str) -> Result<String, String> {
    let mut unsigned = 0;
    let args = f
        .arguments
        .iter()
        .map(|a| argument(module, a.ty, &mut unsigned, v))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("{name}({})", args.join(", ")))
}

/// What a vertex stage returns: the product's `MeshVertex` (its first three members by name), or
/// a position alone.
enum Returned {
    Vertex([String; 3]),
    Position,
}

fn vec_of(module: &Module, ty: naga::Handle<naga::Type>, n: u8) -> bool {
    matches!(module.types[ty].inner, TypeInner::Vector { size, scalar } if size as u8 == n && scalar == naga::Scalar::F32)
}

fn returned(module: &Module, f: &Function) -> Result<Returned, String> {
    let Some(r) = &f.result else {
        return Err("returns nothing".into());
    };
    match &module.types[r.ty].inner {
        TypeInner::Struct { members, .. }
            if members.len() >= 3
                && vec_of(module, members[0].ty, 3)
                && vec_of(module, members[1].ty, 3)
                && vec_of(module, members[2].ty, 2) =>
        {
            let name = |i: usize| {
                members[i]
                    .name
                    .clone()
                    .ok_or_else(|| "a member without a name".to_string())
            };
            Ok(Returned::Vertex([name(0)?, name(1)?, name(2)?]))
        }
        _ if vec_of(module, r.ty, 3) => Ok(Returned::Position),
        _ => Err("returns a value the engine does not take on the GPU".into()),
    }
}

/// `ShaderInputs` filled as the CPU fills it (`inputs_value`): the members the engine knows by
/// their names and types, every other one zero.
fn inputs_fn(module: &Module, i: &Inputs) -> String {
    let mut body = String::from("fn lince_inputs() -> ShaderInputs {\n    var s: ShaderInputs;\n");
    let members = module
        .types
        .iter()
        .find_map(|(_, t)| match (&t.name, &t.inner) {
            (Some(n), TypeInner::Struct { members, .. }) if n == "ShaderInputs" => {
                Some(members.clone())
            }
            _ => None,
        });
    let f = |v: f32| float(v);
    let vf = |v: &[f32]| v.iter().map(|x| float(*x)).collect::<Vec<_>>().join(", ");
    let vu = |v: &[u32]| {
        v.iter()
            .map(|x| format!("{x}u"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    for m in members.unwrap_or_default() {
        let kind = match &module.types[m.ty].inner {
            TypeInner::Scalar(s) => Some((0u8, s.kind)),
            TypeInner::Vector { size, scalar } => Some((*size as u8, scalar.kind)),
            _ => None,
        };
        let Some(name) = m.name.as_deref() else {
            continue;
        };
        let value = match (name, kind) {
            ("size", Some((2, ScalarKind::Float))) => format!("vec2<f32>({})", vf(&i.size)),
            ("time", Some((0, ScalarKind::Float))) => "lince_time()".to_string(),
            ("delta", Some((0, ScalarKind::Float))) => f(if i.motion { 0.016 } else { 0.0 }),
            ("quantity", Some((0, ScalarKind::Float))) => f(i.quantity.unwrap_or(0.0)),
            ("quantity_present", Some((0, ScalarKind::Uint))) => {
                format!("{}u", u32::from(i.quantity.is_some()))
            }
            ("task_state", Some((0, ScalarKind::Uint))) => format!("{}u", i.task_state),
            ("progress", Some((0, ScalarKind::Float))) => f(i.progress.unwrap_or(0.0)),
            ("progress_present", Some((0, ScalarKind::Uint))) => {
                format!("{}u", u32::from(i.progress.is_some()))
            }
            ("numeric0", Some((4, ScalarKind::Float))) => {
                format!("vec4<f32>({})", vf(&i.numeric[..4]))
            }
            ("numeric1", Some((4, ScalarKind::Float))) => {
                format!("vec4<f32>({})", vf(&i.numeric[4..]))
            }
            ("present0", Some((4, ScalarKind::Uint))) => {
                format!("vec4<u32>({})", vu(&i.numeric_present[..4]))
            }
            ("present1", Some((4, ScalarKind::Uint))) => {
                format!("vec4<u32>({})", vu(&i.numeric_present[4..]))
            }
            ("effect_strength", Some((0, ScalarKind::Float))) => "1.0".to_string(),
            ("motion_allowed", Some((0, ScalarKind::Uint))) => format!("{}u", u32::from(i.motion)),
            _ => continue,
        };
        body.push_str(&format!("    s.{name} = {value};\n"));
    }
    body.push_str("    return s;\n}\n");
    body
}

/// A shape's vertex `i` as [`super::shape`] makes it (grid order), and the grid vertex of corner
/// `vi` of its triangles drawn unindexed (its index order, `a, a+1, a+row+1, a, a+row+1, a+row`):
/// `(lince_base, lince_corner, vertices, corners)`.
fn shape_wgsl(shape: Shape) -> (String, String, u32, u32) {
    let corner = |row: u32, cells_x: u32, per_face: u32| {
        format!(
            "fn lince_corner(vi: u32) -> u32 {{\n    let cell = vi / 6u;\n    let c = vi % 6u;\n    let face = cell / {per}u;\n    let k = cell % {per}u;\n    let a = face * {face_v}u + (k / {cx}u) * {row}u + (k % {cx}u);\n    var off = 0u;\n    if (c == 1u) {{ off = 1u; }} else if (c == 2u || c == 4u) {{ off = {row1}u; }} else if (c == 5u) {{ off = {row}u; }}\n    return a + off;\n}}\n",
            per = per_face,
            face_v = row * (row.max(cells_x + 1)),
            cx = cells_x,
            row = row,
            row1 = row + 1
        )
    };
    match shape {
        Shape::Sphere => {
            let row = SECTORS + 1;
            let base = format!(
                "fn lince_base(i: u32) -> LinceVertex {{\n    let stack = i / {row}u;\n    let sector = i % {row}u;\n    let v = f32(stack) / {stacks};\n    let u = f32(sector) / {sectors};\n    let latitude = 3.14159265358979 * v;\n    let longitude = 6.28318530717959 * u;\n    let n = vec3<f32>(sin(latitude) * cos(longitude), cos(latitude), sin(latitude) * sin(longitude));\n    return LinceVertex(n * 0.5, n, vec2<f32>(u, v));\n}}\n",
                stacks = float(STACKS as f32),
                sectors = float(SECTORS as f32)
            );
            let corner = format!(
                "fn lince_corner(vi: u32) -> u32 {{\n    let cell = vi / 6u;\n    let c = vi % 6u;\n    let a = (cell / {SECTORS}u) * {row}u + (cell % {SECTORS}u);\n    var off = 0u;\n    if (c == 1u) {{ off = 1u; }} else if (c == 2u || c == 4u) {{ off = {row1}u; }} else if (c == 5u) {{ off = {row}u; }}\n    return a + off;\n}}\n",
                row1 = row + 1
            );
            (base, corner, row * (STACKS + 1), SECTORS * STACKS * 6)
        }
        Shape::Plane => {
            let row = PLANE_CELLS + 1;
            let base = format!(
                "fn lince_base(i: u32) -> LinceVertex {{\n    let s = f32(i % {row}u) / {cells};\n    let t = f32(i / {row}u) / {cells};\n    return LinceVertex(vec3<f32>(s - 0.5, 0.0, t - 0.5), vec3<f32>(0.0, 1.0, 0.0), vec2<f32>(s, t));\n}}\n",
                cells = float(PLANE_CELLS as f32)
            );
            (
                base,
                corner(row, PLANE_CELLS, PLANE_CELLS * PLANE_CELLS),
                row * row,
                PLANE_CELLS * PLANE_CELLS * 6,
            )
        }
        Shape::Cuboid => {
            let row = FACE_CELLS + 1;
            let base = format!(
                "fn lince_face(f: u32) -> mat3x3<f32> {{\n    let x = vec3<f32>(1.0, 0.0, 0.0);\n    let y = vec3<f32>(0.0, 1.0, 0.0);\n    let z = vec3<f32>(0.0, 0.0, 1.0);\n    if (f == 0u) {{ return mat3x3<f32>(x, y, z); }}\n    if (f == 1u) {{ return mat3x3<f32>(-x, z, y); }}\n    if (f == 2u) {{ return mat3x3<f32>(y, z, x); }}\n    if (f == 3u) {{ return mat3x3<f32>(-y, x, z); }}\n    if (f == 4u) {{ return mat3x3<f32>(z, x, y); }}\n    return mat3x3<f32>(-z, y, x);\n}}\nfn lince_base(i: u32) -> LinceVertex {{\n    let m = lince_face(i / {per}u);\n    let j = i % {per}u;\n    let s = f32(j % {row}u) / {cells};\n    let t = f32(j / {row}u) / {cells};\n    return LinceVertex(m[0] * 0.5 + m[1] * (s - 0.5) + m[2] * (t - 0.5), m[0], vec2<f32>(s, t));\n}}\n",
                per = row * row,
                cells = float(FACE_CELLS as f32)
            );
            (
                base,
                corner(row, FACE_CELLS, FACE_CELLS * FACE_CELLS),
                6 * row * row,
                6 * FACE_CELLS * FACE_CELLS * 6,
            )
        }
    }
}

/// Each function's bound (by index), callees first; the loops found, by function name.
fn bounds(module: &Module) -> (Vec<u32>, Vec<String>) {
    let n = module.functions.len();
    let mut ops: Vec<Option<u32>> = vec![None; n];
    let mut found = Vec::new();
    for _ in 0..n {
        for (h, f) in module.functions.iter() {
            if ops[h.index()].is_some()
                || !callees(&f.body)
                    .iter()
                    .all(|c| ops.get(c.index()).is_some_and(Option::is_some))
            {
                continue;
            }
            let done: Vec<u32> = ops.iter().map(|o| o.unwrap_or(0)).collect();
            let mut loops = Vec::new();
            ops[h.index()] = Some(
                block_ops(&f.body, &done, &mut loops).saturating_add(unemitted(&f.expressions)),
            );
            if !loops.is_empty() {
                found.push(f.name.clone().unwrap_or_else(|| "a function".into()));
            }
        }
    }
    (
        ops.into_iter().map(|o| o.unwrap_or(MAX_OPS + 1)).collect(),
        found,
    )
}

/// The program of recipe `text`, or why it cannot run on the GPU.
pub fn program(text: &str) -> Result<Program, Vec<Diagnostic>> {
    let p = parse(text).ok_or_else(|| plain("Not a mesh recipe."))?;
    if p.texts.iter().map(|t| t.len()).sum::<usize>() > 3 * MAX_SOURCE_BYTES
        || p.texts.iter().map(|t| t.lines().count()).sum::<usize>() > 3 * MAX_LINES
    {
        return Err(plain("The stages are too long for one program."));
    }
    if matches!(p.target, Target::Picture { .. }) && p.shade.is_none() {
        return Err(plain(
            "A picture without a colour stage is drawn on the CPU.",
        ));
    }
    let users = p.texts.join("\n");
    let module = naga::front::wgsl::parse_str(&users).map_err(|e| {
        plain(format!(
            "The stages do not make one program: {}",
            e.message()
        ))
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|e| {
        plain(format!(
            "The stages do not validate as one program: {}",
            e.as_inner()
        ))
    })?;
    if module.functions.len() > MAX_FUNCTIONS {
        return Err(plain(format!(
            "The stages have {} functions; at most {MAX_FUNCTIONS}.",
            module.functions.len()
        )));
    }
    if !module.entry_points.is_empty() {
        return Err(plain("A stage has an entry point."));
    }
    if module
        .global_variables
        .iter()
        .any(|(_, g)| !matches!(g.space, naga::AddressSpace::Private))
    {
        return Err(plain("A stage reads a resource."));
    }
    let (ops, loops) = bounds(&module);
    if !loops.is_empty() {
        return Err(plain(format!(
            "A loop in `{}`: a stage the GPU runs has no loop.",
            loops.join("`, `")
        )));
    }
    let by_name = |name: &str| {
        module
            .functions
            .iter()
            .find(|(_, f)| f.name.as_deref() == Some(name))
    };
    let stage_name = |i: usize, with: &str, alone: &str| {
        if p.texts[i].contains(&format!("fn {with}(")) {
            with.to_string()
        } else {
            alone.to_string()
        }
    };
    let timed = |f: &Function, i: usize| {
        f.arguments.iter().any(|a| matches!(module.types[a.ty].inner, TypeInner::Scalar(s) if s.kind == ScalarKind::Float)) || p.texts[i].contains("time") || p.texts[i].contains("delta")
    };
    let mut vertex_ops = ENGINE_OPS;
    let mut uses_time = false;
    let fail = |why: String| plain(format!("The GPU cannot run this mesh: {why}."));
    let (base, corner, base_vertices, corners) = match p.generate {
        Some((count, i)) => {
            if !(3..=MAX_VERTICES).contains(&count) || count % 3 != 0 {
                return Err(plain(format!(
                    "Generated triangle lists use 3–{MAX_VERTICES} vertices in multiples of three."
                )));
            }
            let (h, f) = by_name("generate_vertex")
                .ok_or_else(|| plain("No `generate_vertex` function."))?;
            vertex_ops = vertex_ops.saturating_add(ops[h.index()]);
            uses_time |= timed(f, i);
            let c = call(&module, f, "generate_vertex", "lince_blank").map_err(&fail)?;
            let body = match returned(&module, f).map_err(&fail)? {
                Returned::Vertex([m0, m1, m2]) => format!(
                    "    let r = {c};\n    let p = r.{m0};\n    let uv = r.{m2};\n    return LinceVertex(select(vec3<f32>(0.0), clamp(p, vec3<f32>(-0.5), vec3<f32>(0.5)), lince_finite3(p)), lince_direction(r.{m1}, vec3<f32>(0.0, 0.0, 1.0)), select(vec2<f32>(0.0), clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), lince_finite2(uv)));\n"
                ),
                Returned::Position => format!(
                    "    let p = {c};\n    return LinceVertex(select(vec3<f32>(0.0), clamp(p, vec3<f32>(-0.5), vec3<f32>(0.5)), lince_finite3(p)), vec3<f32>(0.0, 0.0, 1.0), vec2<f32>(0.0));\n"
                ),
            };
            let base = format!(
                "fn lince_base(lince_index: u32) -> LinceVertex {{\n    let lince_count = {count}u;\n    let lince_blank = LinceVertex(vec3<f32>(0.0), vec3<f32>(0.0, 0.0, 1.0), vec2<f32>(0.0));\n{body}}}\n"
            );
            (
                base,
                "fn lince_corner(vi: u32) -> u32 {\n    return vi;\n}\n".to_string(),
                count,
                count,
            )
        }
        None => shape_wgsl(p.shape),
    };
    let mut deform = String::new();
    let mut limit = 0.0f32;
    if let Some((max, i)) = p.deform {
        limit = displacement(max);
        let name = stage_name(i, "deform_vertex", "deform");
        let (h, f) = by_name(&name).ok_or_else(|| plain(format!("No `{name}` function.")))?;
        vertex_ops = vertex_ops.saturating_add(ops[h.index()]);
        uses_time |= timed(f, i);
        let c = call(&module, f, &name, "v").map_err(&fail)?;
        let limit = float(limit);
        deform = match returned(&module, f).map_err(&fail)? {
            Returned::Vertex([m0, m1, m2]) => format!(
                "    let d = {c};\n    var delta = d.{m0} - v.position;\n    if (!lince_finite3(delta)) {{ delta = vec3<f32>(0.0); }}\n    let k = min({limit} / max(sqrt(dot(delta, delta)), 1e-6), 1.0);\n    let duv = d.{m2};\n    v = LinceVertex(v.position + delta * k, lince_direction(d.{m1}, v.normal), select(v.uv, clamp(duv, vec2<f32>(0.0), vec2<f32>(1.0)), lince_finite2(duv)));\n"
            ),
            Returned::Position => format!(
                "    var delta = {c} - v.position;\n    if (!lince_finite3(delta)) {{ delta = vec3<f32>(0.0); }}\n    let k = min({limit} / max(sqrt(dot(delta, delta)), 1e-6), 1.0);\n    v = LinceVertex(v.position + delta * k, v.normal, v.uv);\n"
            ),
        };
    }
    let shade = match p.shade {
        Some(i) => {
            let name = stage_name(i, "shade_mesh", "shade");
            let (h, f) = by_name(&name).ok_or_else(|| plain(format!("No `{name}` function.")))?;
            vertex_ops = vertex_ops.saturating_add(ops[h.index()]);
            uses_time |= timed(f, i);
            if !f.result.as_ref().is_some_and(|r| vec_of(&module, r.ty, 4)) {
                return Err(fail(format!("`{name}` does not return a `vec4<f32>`")));
            }
            let c = call(&module, f, &name, "v").map_err(&fail)?;
            format!(
                "    let raw = {c};\n    let c = select(vec4<f32>(0.0), clamp(raw, vec4<f32>(0.0), vec4<f32>(1.0)), lince_finite4(raw));\n    return LinceShaded(v, vec4<f32>(c.rgb, 1.0));\n"
            )
        }
        None => "    return LinceShaded(v, vec4<f32>(1.0));\n".to_string(),
    };
    if vertex_ops > MAX_VERTEX_OPS {
        return Err(plain(format!(
            "A vertex evaluates up to {vertex_ops} expressions in all its stages; at most {MAX_VERTEX_OPS}."
        )));
    }
    uses_time &= p.inputs.motion;
    let mut engine = String::from(
        "\n// ── the engine's (stage DR-117): a mesh effect's stages on the GPU ──\nstruct LinceMesh {\n    t: f32,\n    pad0: f32,\n    pad1: f32,\n    pad2: f32,\n}\n\nvar<immediate> lince_mesh: LinceMesh;\n\n",
    );
    engine.push_str(if uses_time {
        "fn lince_time() -> f32 {\n    return lince_mesh.t;\n}\n"
    } else {
        "fn lince_time() -> f32 {\n    return 0.0;\n}\n"
    });
    engine.push_str(&inputs_fn(&module, &p.inputs));
    engine.push_str(
        "struct LinceVertex {\n    position: vec3<f32>,\n    normal: vec3<f32>,\n    uv: vec2<f32>,\n}\n\nstruct LinceShaded {\n    v: LinceVertex,\n    colour: vec4<f32>,\n}\n\nfn lince_finite2(x: vec2<f32>) -> bool {\n    return all(abs(x) <= vec2<f32>(1.0e6));\n}\n\nfn lince_finite3(x: vec3<f32>) -> bool {\n    return all(abs(x) <= vec3<f32>(1.0e6));\n}\n\nfn lince_finite4(x: vec4<f32>) -> bool {\n    return all(abs(x) <= vec4<f32>(1.0e6));\n}\n\nfn lince_direction(n: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {\n    let len = sqrt(dot(n, n));\n    if (lince_finite3(n) && len > 1.0e-6) {\n        return n / len;\n    }\n    return fallback;\n}\n\n",
    );
    engine.push_str(&base);
    engine.push_str(&corner);
    engine.push_str(&format!("fn lince_vertex(lince_index: u32) -> LinceShaded {{\n    let lince_count = {base_vertices}u;\n    var v = lince_base(lince_index);\n{deform}{shade}}}\n\n"));
    let (vertices, ops_bound) = match p.target {
        Target::Picture { eye, focal } => {
            let [r, u, f] = look(eye);
            let v3 = |v: [f32; 3]| {
                format!(
                    "vec3<f32>({}, {}, {})",
                    float(v[0]),
                    float(v[1]),
                    float(v[2])
                )
            };
            engine.push_str(&format!(
                "struct LincePicture {{\n    @builtin(position) clip: vec4<f32>,\n    @location(0) colour: vec4<f32>,\n}}\n\nfn lince_srgb(c: f32) -> f32 {{\n    let x = clamp(c, 0.0, 1.0);\n    return select(1.055 * pow(x, 1.0 / 2.4) - 0.055, x * 12.92, x <= 0.0031308);\n}}\n\n@vertex\nfn {PICTURE_VERTEX}(@builtin(vertex_index) vi: u32) -> LincePicture {{\n    let s = lince_vertex(lince_corner(vi));\n    let d = s.v.position - {eye};\n    var o: LincePicture;\n    // Reversed Z: the depth is the near plane over the distance, nearer is greater.\n    o.clip = vec4<f32>(dot(d, {r}) * {fx}, -dot(d, {u}) * {fy}, {near}, max(dot(d, {f}), {near}));\n    o.colour = vec4<f32>(lince_srgb(s.colour.r), lince_srgb(s.colour.g), lince_srgb(s.colour.b), 1.0);\n    return o;\n}}\n\n@fragment\nfn {PICTURE_FRAGMENT}(@location(0) colour: vec4<f32>) -> @location(0) vec4<f32> {{\n    return colour;\n}}\n",
                eye = v3(eye),
                r = v3(r),
                u = v3(u),
                f = v3(f),
                fx = float(focal[0]),
                fy = float(focal[1]),
                near = float(NEAR)
            ));
            let spread = (u64::from(corners) * u64::from(vertex_ops)).div_ceil(TILE_LEAST_PX);
            let bound = u64::from(FRAGMENT_OPS) + spread;
            if bound > u64::from(MAX_OPS) {
                return Err(plain(format!(
                    "The picture's vertices evaluate up to {bound} expressions a pixel of a tile; at most {MAX_OPS}."
                )));
            }
            (corners, bound as u32)
        }
        Target::Body => {
            if u64::from(base_vertices) * u64::from(vertex_ops) > BODY_MOST_OPS {
                return Err(plain(
                    "The body's vertices evaluate too many expressions for one draw.",
                ));
            }
            let k = float(0.5 / (0.5 + limit).clamp(0.5, 1.0));
            engine.push_str(&format!(
                "@group(0) @binding(0) var<storage, read_write> lince_out: array<u32>;\n\nfn lince_oct(n: vec3<f32>) -> u32 {{\n    let l1 = abs(n.x) + abs(n.y) + abs(n.z);\n    var x = 0.0;\n    var y = 0.0;\n    if (l1 > 0.0) {{\n        x = n.x / l1;\n        y = n.y / l1;\n    }}\n    if (n.z < 0.0) {{\n        let ox = x;\n        let oy = y;\n        x = (1.0 - abs(oy)) * select(-1.0, 1.0, ox >= 0.0);\n        y = (1.0 - abs(ox)) * select(-1.0, 1.0, oy >= 0.0);\n    }}\n    let qx = bitcast<u32>(i32(round(clamp(x, -1.0, 1.0) * 32767.0))) & 0xFFFFu;\n    let qy = bitcast<u32>(i32(round(clamp(y, -1.0, 1.0) * 32767.0))) & 0xFFFFu;\n    return qx | (qy << 16u);\n}}\n\n@compute @workgroup_size({BODY_GROUP})\nfn {BODY_COMPUTE}(@builtin(global_invocation_id) id: vec3<u32>) {{\n    let i = id.x;\n    if (i >= {base_vertices}u) {{\n        return;\n    }}\n    let s = lince_vertex(i);\n    let p = select(vec3<f32>(0.0), clamp(s.v.position * {k}, vec3<f32>(-0.5), vec3<f32>(0.5)), lince_finite3(s.v.position));\n    let o = i * {BODY_WORDS}u;\n    lince_out[o] = bitcast<u32>(p.x);\n    lince_out[o + 1u] = bitcast<u32>(p.y);\n    lince_out[o + 2u] = bitcast<u32>(p.z);\n    lince_out[o + 3u] = lince_oct(lince_direction(s.v.normal, vec3<f32>(0.0, 0.0, 1.0)));\n    lince_out[o + 4u] = bitcast<u32>(s.v.uv.x);\n    lince_out[o + 5u] = bitcast<u32>(s.v.uv.y);\n    lince_out[o + 6u] = pack4x8unorm(s.colour);\n}}\n"
            ));
            (base_vertices, FRAGMENT_OPS)
        }
    };
    let wgsl = format!("{users}\n{engine}");
    let whole = naga::front::wgsl::parse_str(&wgsl).map_err(|e| {
        plain(format!(
            "The stages with the engine's part do not make one program: {}",
            e.message()
        ))
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::IMMEDIATES,
    )
    .validate(&whole)
    .map_err(|e| {
        plain(format!(
            "The stages with the engine's part do not validate: {}",
            e.as_inner()
        ))
    })?;
    Ok(Program {
        wgsl,
        target: p.target,
        vertices,
        vertex_ops,
        ops_bound,
        uses_time,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{Prepared, build, mesh_data};
    use super::*;

    const INPUTS_STRUCT: &str = "struct ShaderInputs { size: vec2<f32>, time: f32, delta: f32, mouse: vec4<f32>, quantity: f32, quantity_present: u32, task_state: u32, effect_strength: f32, motion_allowed: u32, progress: f32, progress_present: u32, padding: u32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32> };";
    const PRELUDE: &[(&str, &str)] = &[
        ("struct ShaderInputs", INPUTS_STRUCT),
        (
            "struct MeshVertex",
            "struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
        (
            "struct MeshPoint",
            "struct MeshPoint { local_position: vec3<f32>, world_position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
    ];
    /// The Showoff's Square (`driver/showoff.rs`, the product's `GENERATED_SPHERE` and `DEFORM_SPHERE`).
    const GENERATE: &str = "fn generate_vertex(index: u32, vertex_count: u32, inputs: ShaderInputs) -> MeshVertex { let cell = index / 6u; let corner = index % 6u; let u = f32(cell % 32u + u32(corner == 1u || corner == 2u || corner == 4u)) / 32.0; let v = f32(cell / 32u + u32(corner == 2u || corner == 4u || corner == 5u)) / 20.0; let longitude = u * 6.2831853; let latitude = v * 3.1415927; let normal = vec3<f32>(sin(latitude) * cos(longitude), cos(latitude), sin(latitude) * sin(longitude)); return MeshVertex(normal * 0.5, normal, vec2<f32>(u, v)); }";
    const DEFORM: &str = "fn deform_vertex(vertex: MeshVertex, inputs: ShaderInputs) -> MeshVertex { let amount = clamp(inputs.quantity * f32(inputs.quantity_present) * 0.02, -0.2, 0.2); let wave = 0.04 * sin(vertex.position.y * 12.0 + inputs.time * 2.0) * f32(inputs.motion_allowed); return MeshVertex(vertex.position + vertex.normal * (amount + wave), vertex.normal, vertex.uv); }";
    const SHADE: &str = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { let bands = 0.5 + 0.5 * sin(point.local_position.y * 22.0 + inputs.time * f32(inputs.motion_allowed)); let color = mix(vec3<f32>(0.08, 0.55, 0.9), vec3<f32>(0.7, 0.25, 0.95), bands); let light = 0.35 + 0.65 * max(dot(normalize(point.normal), normalize(vec3<f32>(0.5, 0.8, 1.0))), 0.0); return vec4<f32>(color * light, 1.0); }";

    fn square() -> Recipe<'static> {
        Recipe {
            shape: Shape::Sphere,
            generate: Some((GENERATE, 32 * 20 * 6)),
            deform: Some((DEFORM, 0.24)),
            shade: Some(SHADE),
            prelude: PRELUDE,
        }
    }

    fn moving() -> Inputs {
        Inputs {
            size: [400.0, 340.0],
            motion: true,
            ..Inputs::default()
        }
    }

    #[test]
    fn a_recipe_reads_back_as_it_was_written() {
        let inputs = Inputs {
            size: [400.0, 340.0],
            quantity: Some(-2.5),
            task_state: 3,
            progress: None,
            numeric: [1.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 7.25],
            numeric_present: [1, 0, 1, 0, 0, 0, 0, 1],
            motion: true,
            time: 9.0,
        };
        let target = Target::Picture {
            eye: [1.6, 1.0, 1.9],
            focal: [2.1, 2.4],
        };
        let text = recipe(&square(), &inputs, target);
        assert!(is_recipe(&text));
        let p = parse(&text).expect("reads back");
        assert_eq!(p.shape, Shape::Sphere);
        assert_eq!(p.generate.map(|g| g.0), Some(3840));
        assert_eq!(p.deform.map(|d| d.0), Some(0.24));
        assert_eq!(p.target, target);
        assert_eq!(
            p.inputs,
            Inputs {
                time: 0.0,
                ..inputs
            }
        );
        assert_eq!(p.texts.len(), 6);
        assert_eq!(p.texts[p.shade.unwrap()], SHADE);
        let both = format!("{DEFORM}\n{SHADE}");
        let shared = recipe(
            &Recipe {
                deform: Some((&both, 0.24)),
                shade: Some(&both),
                ..square()
            },
            &inputs,
            Target::Body,
        );
        let p = parse(&shared).expect("reads back");
        assert_eq!(p.texts.len(), 5);
        assert_eq!(p.deform.unwrap().1, p.shade.unwrap());
        assert!(parse(&text[..text.len() - 2]).is_none());
        assert!(parse(&format!("{text}x")).is_none());
        assert!(
            program("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }")
                .is_err()
        );
    }

    #[test]
    fn the_squares_stages_make_a_picture_and_a_body_that_read_the_time() {
        let picture = program(&recipe(
            &square(),
            &moving(),
            Target::Picture {
                eye: [1.6, 1.0, 1.9],
                focal: [2.0, 2.4],
            },
        ))
        .expect("a picture program");
        assert_eq!(picture.vertices, 3840);
        assert!(picture.uses_time);
        assert!(picture.wgsl.contains(PICTURE_VERTEX) && picture.wgsl.contains(PICTURE_FRAGMENT));
        assert!(
            picture.ops_bound > FRAGMENT_OPS && picture.ops_bound < MAX_OPS,
            "{}",
            picture.ops_bound
        );
        let body = program(&recipe(&square(), &moving(), Target::Body)).expect("a body program");
        assert_eq!(body.vertices, 3840, "the generated sphere's own vertices");
        assert!(body.wgsl.contains(BODY_COMPUTE));
        let still = program(&recipe(
            &square(),
            &Inputs {
                motion: false,
                ..moving()
            },
            Target::Body,
        ))
        .expect("a still body");
        assert!(!still.uses_time);
        assert!(
            still
                .wgsl
                .contains("fn lince_time() -> f32 {\n    return 0.0;")
        );
        for (shape, vertices) in [
            (Shape::Sphere, 21 * 33),
            (Shape::Plane, 17 * 17),
            (Shape::Cuboid, 6 * 81),
        ] {
            let r = Recipe {
                shape,
                generate: None,
                ..square()
            };
            let body = program(&recipe(&r, &moving(), Target::Body)).expect("a shape's body");
            assert_eq!(body.vertices, vertices, "{shape:?}");
            assert_eq!(
                body.vertices as usize,
                build(&r, &moving()).expect("builds").vertices.len(),
                "{shape:?}"
            );
            let picture = program(&recipe(
                &r,
                &moving(),
                Target::Picture {
                    eye: [1.6, 1.0, 1.9],
                    focal: [2.0, 2.4],
                },
            ))
            .expect("a shape's picture");
            assert_eq!(
                picture.vertices as usize,
                super::super::shape(shape).indices.len(),
                "{shape:?}"
            );
        }
    }

    #[test]
    fn what_the_gpu_cannot_run_is_refused() {
        let spin = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { var s = 0.0; loop { s += 1.0; if s > 4.0 { break; } } return vec4<f32>(s); }";
        let e = program(&recipe(
            &Recipe {
                shade: Some(spin),
                ..square()
            },
            &moving(),
            Target::Body,
        ))
        .expect_err("a loop");
        assert!(e[0].message.contains("loop"), "{e:?}");
        let twice = "fn helper() -> f32 { return 1.0; }\nfn deform_vertex(vertex: MeshVertex, inputs: ShaderInputs) -> MeshVertex { return vertex; }";
        let again = "fn helper() -> f32 { return 2.0; }\nfn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(helper()); }";
        assert!(
            program(&recipe(
                &Recipe {
                    deform: Some((twice, 0.2)),
                    shade: Some(again),
                    ..square()
                },
                &moving(),
                Target::Body
            ))
            .is_err()
        );
        assert!(
            program(&recipe(
                &Recipe {
                    shade: None,
                    ..square()
                },
                &moving(),
                Target::Picture {
                    eye: [0.0, 0.0, 3.0],
                    focal: [2.4, 2.4]
                }
            ))
            .is_err()
        );
        let resource = "@group(0) @binding(0) var<storage> data: array<f32>;\nfn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(data[0]); }";
        assert!(
            program(&recipe(
                &Recipe {
                    shade: Some(resource),
                    ..square()
                },
                &moving(),
                Target::Body
            ))
            .is_err()
        );
    }

    /// The body's arena vertices at time 0 are those of the CPU's mesh (positions and colours; the
    /// shader itself is checked on a device by the Stage's `mesh_motion_gpu`). Here: the program's
    /// own words for the transform are the CPU's constants.
    #[test]
    fn a_bodys_transform_is_the_arenas() {
        let r = square();
        let body = program(&recipe(&r, &moving(), Target::Body)).expect("a body program");
        let k = 0.5 / (0.5 + 0.24f32);
        assert!(
            body.wgsl.contains(&format!("s.v.position * {}", float(k))),
            "the arena's scale"
        );
        let g = Prepared::new(&r, &moving())
            .expect("prepares")
            .at(&Inputs {
                time: 1.0,
                ..moving()
            })
            .expect("at a time");
        assert_eq!(
            mesh_data(&g).expect("arena data").vertices.len() as u32,
            body.vertices
        );
    }
}
