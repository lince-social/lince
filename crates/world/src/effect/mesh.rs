//! The mesh mode's geometry (`04c` C8 "deform", first form; the Stage's DR-104): an effect's
//! shape — sphere, plane or cuboid —, triangles a user's function generates, and the user's
//! vertex deformation, all made on the CPU.
//!
//! A mesh effect of the product has up to three stages besides its colour:
//!
//! | Stage | The user's function | What the engine does with its result |
//! | --- | --- | --- |
//! | geometry | `generate_vertex(index, vertex_count, inputs) -> MeshVertex`, 3 to [`MAX_VERTICES`] vertices in threes | positions kept inside the unit cube (−0.5 to 0.5), a normal that is no direction replaced by +z, texture coordinates kept in 0–1 |
//! | deformation | `deform_vertex(vertex, inputs) -> MeshVertex` | the vertex moved by at most the effect's displacement limit (0 to [`MAX_DISPLACEMENT`]); a result that is no number leaves the vertex as it was |
//! | colour at a point | `shade_mesh(point, inputs) -> vec4<f32>`, or `shade(uv, inputs)` | one colour per vertex, 0–1 |
//!
//! [`build`] runs them in that order with [`super::eval`], one call per vertex, under two fuel
//! bounds: [`CALL_FUEL`] for one call and [`BUILD_FUEL`] for the whole mesh. The Stage's own forms
//! are taken too (`deform(p, t) -> vec3`, `shade(uv, t)`): an argument is given by its type, so a
//! stage names the inputs it reads.
//!
//! **What this form is not:** the deformation and the colour at a point are evaluated when the
//! mesh is built, at one time — a deformation that reads the time is still until it is built
//! again ([`Prepared`] builds it again at another time cheaply: its stages parsed once, the
//! triangles kept when they do not move, each stage evaluated once per distinct vertex). On the
//! GPU, behind its own gate (`mesh-motion`, the Stage's DR-117), [`gpu`] makes the same stages one
//! program whose only input that changes is the time: C8's deform job for a body (a compute pass
//! writing a private vertex buffer each frame) and a picture's triangles drawn by a vertex stage.
//!
//! **Never compiled or run** (28 November, code only). No GPU code here; the Program calls
//! [`build`] only behind the gate `mesh-effect` (`lince_wire::unvalidated`).

/// The stages as one GPU program, for a mesh that moves with the time (the Stage's DR-117; gated:
/// `mesh-motion`).
pub mod gpu;

use super::eval::{Machine, S, Stop, Value, zero};
use super::{Diagnostic, MAX_LINES, MAX_SOURCE_BYTES};
use crate::math::Vec3;
use naga::{Function, Handle, Module, ScalarKind, TypeInner};

/// The most vertices a mesh effect has (the product's limit for generated triangles; the built-in
/// shapes have fewer).
pub const MAX_VERTICES: u32 = 4096;
/// The most indices: every vertex in three triangles' corners at most.
pub const MAX_INDICES: usize = 3 * MAX_VERTICES as usize;
/// The largest displacement limit of a deformation, in units of the shape's cube.
pub const MAX_DISPLACEMENT: f32 = 0.5;
/// Steps of evaluation one call of a stage may take.
pub const CALL_FUEL: u32 = 16_384;
/// Steps of evaluation one mesh may take in all its stages.
pub const BUILD_FUEL: u32 = 12_000_000;
/// How often a moving mesh is drawn again, wherever it is drawn (the Program's CPU picture, the
/// Stage's GPU picture and body, DR-117): [`MOVING_RATE`] times a second at 1 device px per
/// logical px, in proportion to the scale it is shown at, within [`MOVING_RATE_LEAST`] and
/// [`MOVING_RATE_MOST`] ([`moving_rate`]). The old preview moved about ten times a second.
pub const MOVING_RATE: f32 = 10.0;
pub const MOVING_RATE_LEAST: f32 = 2.0;
pub const MOVING_RATE_MOST: f32 = 30.0;

/// Times a second a moving mesh shown at `scale` device px per logical px is drawn again.
pub fn moving_rate(scale: f32) -> f32 {
    if scale.is_finite() {
        (MOVING_RATE * scale).clamp(MOVING_RATE_LEAST, MOVING_RATE_MOST)
    } else {
        MOVING_RATE
    }
}

/// A component past this is no number for the stages (the product's rule).
const HUGE: f32 = 1.0e6;

/// The sphere's sectors and stacks, and the cells along a side of the plane and of a cuboid's
/// face (finer than their outline needs: the colour is evaluated per vertex).
const SECTORS: u32 = 32;
const STACKS: u32 = 20;
const PLANE_CELLS: u32 = 16;
const FACE_CELLS: u32 = 8;

/// The built-in shapes, each within the unit cube centred on the origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// Radius 0.5.
    #[default]
    Sphere,
    /// 1 × 1 in the xz plane, facing +y.
    Plane,
    /// 1 × 1 × 1.
    Cuboid,
}

/// One vertex as the stages see it (the product's `MeshVertex`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// A mesh effect's geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    pub vertices: Vec<MeshVertex>,
    /// Triangles, wound by the World's rule (`(b − a) × (c − a)` points out).
    pub indices: Vec<u32>,
    /// A colour per vertex (0–1) where a colour stage ran; empty: white.
    pub colours: Vec<[f32; 4]>,
    /// Half the side of the cube the mesh stays in: 0.5 and the displacement limit.
    pub extent: f32,
    /// A mesh that moves with the time, as an item's body: the recipe of its body program
    /// ([`gpu::recipe`], [`gpu::Target::Body`]), with which the Stage draws its vertices again
    /// each frame on the GPU (gated: `mesh-motion`). `None`: still, or drawn as it is.
    pub motion: Option<std::sync::Arc<str>>,
}

/// The product's inputs the stages read (`ShaderInputs`, by member name; the rest is zero).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    pub size: [f32; 2],
    pub time: f32,
    pub quantity: Option<f32>,
    /// Eight authorized binding readings, in declaration order.
    pub numeric: [f32; 8],
    /// A missing reading is distinct from a numeric zero.
    pub numeric_present: [u32; 8],
    pub task_state: u32,
    pub progress: Option<f32>,
    /// Whether motion is allowed (`motion_allowed`).
    pub motion: bool,
}

/// What a mesh is built from.
#[derive(Clone, Copy, Debug)]
pub struct Recipe<'a> {
    pub shape: Shape,
    /// Generated triangles in place of the shape: the stage's text and its vertex count.
    pub generate: Option<(&'a str, u32)>,
    /// The deformation: the stage's text and its displacement limit.
    pub deform: Option<(&'a str, f32)>,
    /// The colour stage's text (`shade_mesh`, or `shade` over the texture coordinates).
    pub shade: Option<&'a str>,
    /// Declarations a stage's text is followed by (the product's `ShaderInputs`, `MeshVertex` and
    /// `MeshPoint`), after its last line so its own lines keep their numbers: each a marker and
    /// the declaration, left out of a text that contains the marker (it declares its own).
    pub prelude: &'a [(&'a str, &'a str)],
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn finite<const N: usize>(v: [f32; N]) -> bool {
    v.iter().all(|x| x.abs() <= HUGE)
}

/// `n` as a unit direction; `None` when it is none.
fn direction(n: [f32; 3]) -> Option<[f32; 3]> {
    let len = dot(n, n).sqrt();
    (finite(n) && len > 1.0e-6).then(|| [n[0] / len, n[1] / len, n[2] / len])
}

/// A square of `cells` × `cells` cells facing `n`, `offset` along it, its sides along `u` and `v`.
fn grid(g: &mut Geometry, n: [f32; 3], u: [f32; 3], v: [f32; 3], offset: f32, cells: u32) {
    let base = g.vertices.len() as u32;
    for b in 0..=cells {
        for a in 0..=cells {
            let (s, t) = (a as f32 / cells as f32, b as f32 / cells as f32);
            let position =
                [0usize, 1, 2].map(|k| n[k] * offset + u[k] * (s - 0.5) + v[k] * (t - 0.5));
            g.vertices.push(MeshVertex {
                position,
                normal: n,
                uv: [s, t],
            });
        }
    }
    let row = cells + 1;
    for b in 0..cells {
        for a in 0..cells {
            let i = base + b * row + a;
            g.indices
                .extend_from_slice(&[i, i + 1, i + row + 1, i, i + row + 1, i + row]);
        }
    }
}

/// Winds every triangle by the World's rule: `(b − a) × (c − a)` on the side its vertices'
/// normals point to.
fn orient(g: &mut Geometry) {
    let Geometry {
        vertices, indices, ..
    } = g;
    for t in indices.as_chunks_mut::<3>().0 {
        let (Some(a), Some(b), Some(c)) = (
            vertices.get(t[0] as usize),
            vertices.get(t[1] as usize),
            vertices.get(t[2] as usize),
        ) else {
            continue;
        };
        let face = cross(sub(b.position, a.position), sub(c.position, a.position));
        if dot(face, add(add(a.normal, b.normal), c.normal)) < 0.0 {
            t.swap(1, 2);
        }
    }
}

/// A built-in shape: the sphere as 32 sectors by 20 stacks (texture coordinates around and down
/// it), the plane and each face of the cuboid as a grid with texture coordinates 0–1 across it.
pub fn shape(shape: Shape) -> Geometry {
    let mut g = Geometry {
        extent: 0.5,
        ..Default::default()
    };
    match shape {
        Shape::Sphere => {
            for i in 0..=STACKS {
                let v = i as f32 / STACKS as f32;
                let latitude = std::f32::consts::PI * v;
                for j in 0..=SECTORS {
                    let u = j as f32 / SECTORS as f32;
                    let longitude = std::f32::consts::TAU * u;
                    let n = [
                        latitude.sin() * longitude.cos(),
                        latitude.cos(),
                        latitude.sin() * longitude.sin(),
                    ];
                    g.vertices.push(MeshVertex {
                        position: [n[0] * 0.5, n[1] * 0.5, n[2] * 0.5],
                        normal: n,
                        uv: [u, v],
                    });
                }
            }
            let row = SECTORS + 1;
            for i in 0..STACKS {
                for j in 0..SECTORS {
                    let a = i * row + j;
                    g.indices
                        .extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
                }
            }
        }
        Shape::Plane => grid(
            &mut g,
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            0.0,
            PLANE_CELLS,
        ),
        Shape::Cuboid => {
            const X: [f32; 3] = [1.0, 0.0, 0.0];
            const Y: [f32; 3] = [0.0, 1.0, 0.0];
            const Z: [f32; 3] = [0.0, 0.0, 1.0];
            let neg = |v: [f32; 3]| [-v[0], -v[1], -v[2]];
            for (n, u, v) in [
                (X, Y, Z),
                (neg(X), Z, Y),
                (Y, Z, X),
                (neg(Y), X, Z),
                (Z, X, Y),
                (neg(Z), Y, X),
            ] {
                grid(&mut g, n, u, v, 0.5, FACE_CELLS);
            }
        }
    }
    orient(&mut g);
    g
}

/// One stage: its module, parsed and validated, and its function.
pub struct Stage {
    module: Module,
    function: Handle<Function>,
    name: String,
    /// Whether it may read the time: its text names it (`time`, `delta`) or the function takes a
    /// float (the Stage's `t`).
    timed: bool,
}

/// The stage `name` of `text` followed by the declarations of `prelude` it does not make itself.
/// Findings name the user's lines.
pub fn stage(text: &str, prelude: &[(&str, &str)], name: &str) -> Result<Stage, Vec<Diagnostic>> {
    let lines = text.lines().count();
    if text.len() > MAX_SOURCE_BYTES || lines > MAX_LINES {
        return Err(vec![Diagnostic::plain(format!(
            "`{name}`: a stage is at most {} KiB and {MAX_LINES} lines.",
            MAX_SOURCE_BYTES >> 10
        ))]);
    }
    let mut wrapped = String::from(text);
    for (marker, declaration) in prelude {
        if !text.contains(marker) {
            wrapped.push('\n');
            wrapped.push_str(declaration);
        }
    }
    let module = naga::front::wgsl::parse_str(&wrapped).map_err(|e| {
        let at = e
            .location(&wrapped)
            .filter(|l| l.line_number as usize <= lines);
        vec![Diagnostic {
            line: at.map(|l| l.line_number),
            column: at.map(|l| l.line_position),
            message: e.message().to_string(),
        }]
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|e| {
        let span = e.spans().next().map(|(s, _)| *s);
        vec![Diagnostic::at(span, &wrapped, e.as_inner().to_string())]
    })?;
    let Some(function) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some(name))
        .map(|(h, _)| h)
    else {
        return Err(vec![Diagnostic::plain(format!("No `{name}` function."))]);
    };
    let f = &module.functions[function];
    let float = f.arguments.iter().any(
        |a| matches!(module.types[a.ty].inner, TypeInner::Scalar(s) if s.kind == ScalarKind::Float),
    );
    let timed = float || text.contains("time") || text.contains("delta");
    Ok(Stage {
        module,
        function,
        name: name.to_string(),
        timed,
    })
}

/// What one call of a stage is given.
struct Point<'a> {
    index: u32,
    count: u32,
    vertex: &'a MeshVertex,
    inputs: &'a Inputs,
}

/// The product's inputs as a value of the struct with `members`: the members this engine knows
/// by their names, the rest zero.
fn inputs_value(
    module: &Module,
    members: &[naga::StructMember],
    inputs: &Inputs,
) -> Result<Value, Stop> {
    members
        .iter()
        .map(|m| {
            let kind = match &module.types[m.ty].inner {
                TypeInner::Scalar(s) => Some((0u8, s.kind)),
                TypeInner::Vector { size, scalar } => Some((*size as u8, scalar.kind)),
                _ => None,
            };
            Ok(match (m.name.as_deref(), kind) {
                (Some("size"), Some((2, ScalarKind::Float))) => Value::floats(&inputs.size),
                (Some("time"), Some((0, ScalarKind::Float))) => Value::f(inputs.time),
                (Some("delta"), Some((0, ScalarKind::Float))) => {
                    Value::f(if inputs.motion { 0.016 } else { 0.0 })
                }
                (Some("quantity"), Some((0, ScalarKind::Float))) => {
                    Value::f(inputs.quantity.unwrap_or(0.0))
                }
                (Some("quantity_present"), Some((0, ScalarKind::Uint))) => {
                    Value::u(inputs.quantity.is_some() as u32)
                }
                (Some("task_state"), Some((0, ScalarKind::Uint))) => Value::u(inputs.task_state),
                (Some("progress"), Some((0, ScalarKind::Float))) => {
                    Value::f(inputs.progress.unwrap_or(0.0))
                }
                (Some("progress_present"), Some((0, ScalarKind::Uint))) => {
                    Value::u(inputs.progress.is_some() as u32)
                }
                (Some("numeric0"), Some((4, ScalarKind::Float))) => {
                    Value::floats(&inputs.numeric[..4])
                }
                (Some("numeric1"), Some((4, ScalarKind::Float))) => {
                    Value::floats(&inputs.numeric[4..])
                }
                (Some("present0"), Some((4, ScalarKind::Uint))) => {
                    Value::Vector(4, std::array::from_fn(|i| S::U(inputs.numeric_present[i])))
                }
                (Some("present1"), Some((4, ScalarKind::Uint))) => Value::Vector(
                    4,
                    std::array::from_fn(|i| S::U(inputs.numeric_present[4 + i])),
                ),
                (Some("effect_strength"), Some((0, ScalarKind::Float))) => Value::f(1.0),
                (Some("motion_allowed"), Some((0, ScalarKind::Uint))) => {
                    Value::u(inputs.motion as u32)
                }
                _ => zero(module, m.ty)?,
            })
        })
        .collect::<Result<Vec<Value>, Stop>>()
        .map(Value::Struct)
}

/// The arguments of `f` at `at`, each by its type: an unsigned number is the vertex's index, then
/// the vertex count; a float the time; a `vec2` the texture coordinates; a `vec3` the position;
/// `ShaderInputs`, `MeshVertex` and `MeshPoint` the product's structs.
fn arguments(module: &Module, f: &Function, at: &Point<'_>) -> Result<Vec<Value>, String> {
    let mut whole = [at.index, at.count].into_iter();
    let v = at.vertex;
    f.arguments
        .iter()
        .map(|a| {
            let ty = &module.types[a.ty];
            match &ty.inner {
                TypeInner::Scalar(s) if s.kind == ScalarKind::Uint => {
                    Ok(Value::u(whole.next().unwrap_or(0)))
                }
                TypeInner::Scalar(s) if s.kind == ScalarKind::Float => Ok(Value::f(at.inputs.time)),
                TypeInner::Vector { size, scalar }
                    if scalar.kind == ScalarKind::Float && *size as u8 == 2 =>
                {
                    Ok(Value::floats(&v.uv))
                }
                TypeInner::Vector { size, scalar }
                    if scalar.kind == ScalarKind::Float && *size as u8 == 3 =>
                {
                    Ok(Value::floats(&v.position))
                }
                TypeInner::Struct { members, .. } => match (ty.name.as_deref(), members.len()) {
                    (Some("ShaderInputs"), _) => {
                        inputs_value(module, members, at.inputs).map_err(|stop| stop.to_string())
                    }
                    (Some("MeshVertex"), 3) => Ok(Value::Struct(vec![
                        Value::floats(&v.position),
                        Value::floats(&v.normal),
                        Value::floats(&v.uv),
                    ])),
                    (Some("MeshPoint"), 4) => Ok(Value::Struct(vec![
                        Value::floats(&v.position),
                        Value::floats(&v.position),
                        Value::floats(&v.normal),
                        Value::floats(&v.uv),
                    ])),
                    (name, _) => Err(format!(
                        "an argument of type `{}` is not one the engine gives",
                        name.unwrap_or("?")
                    )),
                },
                _ => Err("an argument of a type the engine does not give".to_string()),
            }
        })
        .collect()
}

/// One call of `stage` at `at`, out of the mesh's fuel `left`.
fn call(
    machine: &mut Machine<'_>,
    stage: &Stage,
    at: &Point<'_>,
    left: &mut u32,
) -> Result<Value, Vec<Diagnostic>> {
    let fail = |why: String| vec![Diagnostic::plain(format!("`{}`: {why}.", stage.name))];
    let f = &stage.module.functions[stage.function];
    let args = arguments(&stage.module, f, at).map_err(&fail)?;
    let fuel = (*left).min(CALL_FUEL);
    let out = machine.call(stage.function, args, fuel);
    *left = left.saturating_sub(fuel.saturating_sub(machine.fuel()));
    out.map_err(|stop| fail(stop.to_string()))
}

/// A vertex as a stage returns it: position, normal and texture coordinates.
type StageVertex = ([f32; 3], Option<[f32; 3]>, Option<[f32; 2]>);

/// A stage's result as a vertex: a struct of position, normal and texture coordinates (the
/// product's `MeshVertex`), or a position alone.
fn vertex_of(v: &Value) -> Option<StageVertex> {
    match v {
        Value::Struct(m) if m.len() >= 3 => Some((
            m[0].as_floats::<3>()?,
            m[1].as_floats::<3>(),
            m[2].as_floats::<2>(),
        )),
        other => Some((other.as_floats::<3>()?, None, None)),
    }
}

fn wrong_result(stage: &Stage) -> Vec<Diagnostic> {
    vec![Diagnostic::plain(format!(
        "`{}` returns a value the engine does not take.",
        stage.name
    ))]
}

/// The mesh of `recipe` with `inputs`: its shape or generated triangles, deformed, coloured.
/// Findings are the stages' own: a text that does not parse, a function that is missing, takes
/// too many steps or uses what the stages do not take.
pub fn build(recipe: &Recipe<'_>, inputs: &Inputs) -> Result<Geometry, Vec<Diagnostic>> {
    let mut left = BUILD_FUEL;
    let mut g = match recipe.generate {
        Some((text, count)) => generated(
            &generate_stage(text, count, recipe.prelude)?,
            count,
            inputs,
            &mut left,
        )?,
        None => shape(recipe.shape),
    };
    let mut limit = 0.0f32;
    if let Some((text, max)) = recipe.deform {
        limit = displacement(max);
        deformed(
            &mut g,
            &deform_stage(text, recipe.prelude)?,
            limit,
            recipe.generate.is_none(),
            inputs,
            &mut left,
        )?;
    }
    if let Some(text) = recipe.shade {
        shaded(
            &mut g,
            &shade_stage(text, recipe.prelude)?,
            inputs,
            &mut left,
        )?;
    }
    g.extent = 0.5 + limit;
    Ok(g)
}

fn generate_stage(
    text: &str,
    count: u32,
    prelude: &[(&str, &str)],
) -> Result<Stage, Vec<Diagnostic>> {
    if !(3..=MAX_VERTICES).contains(&count) || !count.is_multiple_of(3) {
        return Err(vec![Diagnostic::plain(format!(
            "Generated triangle lists use 3–{MAX_VERTICES} vertices in multiples of three."
        ))]);
    }
    stage(text, prelude, "generate_vertex")
}

fn deform_stage(text: &str, prelude: &[(&str, &str)]) -> Result<Stage, Vec<Diagnostic>> {
    stage(
        text,
        prelude,
        if text.contains("fn deform_vertex(") {
            "deform_vertex"
        } else {
            "deform"
        },
    )
}

fn shade_stage(text: &str, prelude: &[(&str, &str)]) -> Result<Stage, Vec<Diagnostic>> {
    stage(
        text,
        prelude,
        if text.contains("fn shade_mesh(") {
            "shade_mesh"
        } else {
            "shade"
        },
    )
}

fn displacement(max: f32) -> f32 {
    if max.is_finite() {
        max.clamp(0.0, MAX_DISPLACEMENT)
    } else {
        0.0
    }
}

/// The triangles `stage` generates, `count` vertices.
fn generated(
    stage: &Stage,
    count: u32,
    inputs: &Inputs,
    left: &mut u32,
) -> Result<Geometry, Vec<Diagnostic>> {
    let mut machine = Machine::new(&stage.module);
    let blank = MeshVertex {
        position: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        uv: [0.0; 2],
    };
    let mut g = Geometry {
        vertices: Vec::with_capacity(count as usize),
        indices: (0..count).collect(),
        colours: Vec::new(),
        extent: 0.5,
        motion: None,
    };
    for index in 0..count {
        let out = call(
            &mut machine,
            stage,
            &Point {
                index,
                count,
                vertex: &blank,
                inputs,
            },
            left,
        )?;
        let (p, n, uv) = vertex_of(&out).ok_or_else(|| wrong_result(stage))?;
        g.vertices.push(MeshVertex {
            position: if finite(p) {
                p.map(|x| x.clamp(-0.5, 0.5))
            } else {
                [0.0; 3]
            },
            normal: n.and_then(direction).unwrap_or([0.0, 0.0, 1.0]),
            uv: uv
                .filter(|uv| finite(*uv))
                .map_or([0.0; 2], |uv| uv.map(|x| x.clamp(0.0, 1.0))),
        });
    }
    Ok(g)
}

/// For each vertex, the first vertex equal to it, where `stage` gives equal vertices equal
/// results — it reads no vertex index or count (an unsigned argument) — so each distinct vertex
/// is evaluated once (a generated sphere repeats each corner up to six times). `None` otherwise.
fn firsts(stage: &Stage, g: &Geometry) -> Option<Vec<u32>> {
    let f = &stage.module.functions[stage.function];
    if f.arguments.iter().any(|a| matches!(stage.module.types[a.ty].inner, TypeInner::Scalar(s) if s.kind == ScalarKind::Uint)) {
        return None;
    }
    let mut seen: std::collections::HashMap<[u32; 8], u32> =
        std::collections::HashMap::with_capacity(g.vertices.len());
    Some(
        g.vertices
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let p = v.position.map(f32::to_bits);
                let n = v.normal.map(f32::to_bits);
                let uv = v.uv.map(f32::to_bits);
                *seen
                    .entry([p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1]])
                    .or_insert(i as u32)
            })
            .collect(),
    )
}

/// `g` deformed by `stage`, each vertex moved by `limit` at most; a shape's triangles wound by
/// their normals again (`orient_shape`).
fn deformed(
    g: &mut Geometry,
    stage: &Stage,
    limit: f32,
    orient_shape: bool,
    inputs: &Inputs,
    left: &mut u32,
) -> Result<(), Vec<Diagnostic>> {
    let count = g.vertices.len() as u32;
    let same = firsts(stage, g);
    let mut machine = Machine::new(&stage.module);
    for index in 0..count {
        if let Some(first) = same
            .as_ref()
            .map(|s| s[index as usize])
            .filter(|f| *f != index)
        {
            g.vertices[index as usize] = g.vertices[first as usize];
            continue;
        }
        let original = g.vertices[index as usize];
        let out = call(
            &mut machine,
            stage,
            &Point {
                index,
                count,
                vertex: &original,
                inputs,
            },
            left,
        )?;
        let (p, n, uv) = vertex_of(&out).ok_or_else(|| wrong_result(stage))?;
        let delta = sub(p, original.position);
        let delta = if finite(delta) { delta } else { [0.0; 3] };
        let k = (limit / dot(delta, delta).sqrt().max(1.0e-6)).min(1.0);
        g.vertices[index as usize] = MeshVertex {
            position: add(
                original.position,
                [delta[0] * k, delta[1] * k, delta[2] * k],
            ),
            normal: n.and_then(direction).unwrap_or(original.normal),
            uv: uv
                .filter(|uv| finite(*uv))
                .map_or(original.uv, |uv| uv.map(|x| x.clamp(0.0, 1.0))),
        };
    }
    if orient_shape {
        orient(g);
    }
    Ok(())
}

/// A colour per vertex of `g` from `stage`.
fn shaded(
    g: &mut Geometry,
    stage: &Stage,
    inputs: &Inputs,
    left: &mut u32,
) -> Result<(), Vec<Diagnostic>> {
    let count = g.vertices.len() as u32;
    let same = firsts(stage, g);
    let mut machine = Machine::new(&stage.module);
    g.colours.clear();
    g.colours.reserve(count as usize);
    for index in 0..count {
        if let Some(first) = same
            .as_ref()
            .map(|s| s[index as usize])
            .filter(|f| *f != index)
        {
            let c = g.colours[first as usize];
            g.colours.push(c);
            continue;
        }
        let vertex = g.vertices[index as usize];
        let out = call(
            &mut machine,
            stage,
            &Point {
                index,
                count,
                vertex: &vertex,
                inputs,
            },
            left,
        )?;
        let raw = out.as_floats::<4>().ok_or_else(|| wrong_result(stage))?;
        let c = if finite(raw) {
            raw.map(|x| x.clamp(0.0, 1.0))
        } else {
            [0.0; 4]
        };
        g.colours.push([c[0], c[1], c[2], 1.0]);
    }
    Ok(())
}

/// A mesh built again at other times (a picture that moves with the time): its stages parsed
/// once, its shape or generated triangles kept when they do not read the time, each stage
/// evaluated once per distinct vertex where it can be. The same geometry as [`build`] at each
/// time.
pub struct Prepared {
    shape: Shape,
    generate: Option<(Stage, u32)>,
    /// The shape or the generated triangles, where they do not move.
    base: Option<Geometry>,
    deform: Option<(Stage, f32)>,
    shade: Option<Stage>,
}

impl Prepared {
    /// `recipe` parsed, its triangles made with `inputs` where they do not read the time.
    pub fn new(recipe: &Recipe<'_>, inputs: &Inputs) -> Result<Prepared, Vec<Diagnostic>> {
        let generate = match recipe.generate {
            Some((text, count)) => Some((generate_stage(text, count, recipe.prelude)?, count)),
            None => None,
        };
        let deform = match recipe.deform {
            Some((text, max)) => Some((deform_stage(text, recipe.prelude)?, displacement(max))),
            None => None,
        };
        let shade = match recipe.shade {
            Some(text) => Some(shade_stage(text, recipe.prelude)?),
            None => None,
        };
        let mut left = BUILD_FUEL;
        let base = match &generate {
            Some((stage, count)) if !stage.timed => {
                Some(generated(stage, *count, inputs, &mut left)?)
            }
            Some(_) => None,
            None => Some(shape(recipe.shape)),
        };
        Ok(Prepared {
            shape: recipe.shape,
            generate,
            base,
            deform,
            shade,
        })
    }

    /// Whether a stage may read the time: built at another time, it may differ.
    pub fn moves(&self) -> bool {
        self.generate.as_ref().is_some_and(|g| g.0.timed)
            || self.deform.as_ref().is_some_and(|d| d.0.timed)
            || self.shade.as_ref().is_some_and(|s| s.timed)
    }

    /// The mesh with `inputs` (their time).
    pub fn at(&self, inputs: &Inputs) -> Result<Geometry, Vec<Diagnostic>> {
        let mut left = BUILD_FUEL;
        let mut g = match (&self.base, &self.generate) {
            (Some(base), _) => base.clone(),
            (None, Some((stage, count))) => generated(stage, *count, inputs, &mut left)?,
            (None, None) => shape(self.shape),
        };
        let mut limit = 0.0f32;
        if let Some((stage, max)) = &self.deform {
            limit = *max;
            deformed(
                &mut g,
                stage,
                limit,
                self.generate.is_none(),
                inputs,
                &mut left,
            )?;
        }
        if let Some(stage) = &self.shade {
            shaded(&mut g, stage, inputs, &mut left)?;
        }
        g.extent = 0.5 + limit;
        Ok(g)
    }
}

/// `g` as a mesh of the World's arena, one level; `None` for a geometry outside the limits
/// (no vertex, more than [`MAX_VERTICES`], indices that are no triangles or name no vertex).
pub fn mesh_data(g: &Geometry) -> Option<crate::mesh::MeshData> {
    let n = g.vertices.len();
    if n == 0
        || n > MAX_VERTICES as usize
        || g.indices.is_empty()
        || !g.indices.len().is_multiple_of(3)
        || g.indices.len() > MAX_INDICES
        || g.indices.iter().any(|i| *i as usize >= n)
    {
        return None;
    }
    let k = 0.5
        / if g.extent.is_finite() {
            g.extent.clamp(0.5, 0.5 + MAX_DISPLACEMENT)
        } else {
            0.5
        };
    let vertices = g
        .vertices
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let (p, nrm) = (v.position, direction(v.normal).unwrap_or([0.0, 0.0, 1.0]));
            let p = if finite(p) {
                p.map(|x| (x * k).clamp(-0.5, 0.5))
            } else {
                [0.0; 3]
            };
            crate::mesh::vertex(
                Vec3::new(p[0], p[1], p[2]),
                Vec3::new(nrm[0], nrm[1], nrm[2]),
                v.uv,
                g.colours.get(i).copied().unwrap_or([1.0; 4]),
            )
        })
        .collect();
    Some(crate::mesh::MeshData::single(vertices, g.indices.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRELUDE: &[(&str, &str)] = &[
        (
            "struct ShaderInputs",
            "struct ShaderInputs { size: vec2<f32>, time: f32, quantity: f32, quantity_present: u32, motion_allowed: u32 };",
        ),
        (
            "struct MeshVertex",
            "struct MeshVertex { position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
        (
            "struct MeshPoint",
            "struct MeshPoint { local_position: vec3<f32>, world_position: vec3<f32>, normal: vec3<f32>, uv: vec2<f32> };",
        ),
    ];

    #[test]
    fn the_shapes_stay_in_the_unit_cube_and_wind_outwards() {
        for s in [Shape::Sphere, Shape::Plane, Shape::Cuboid] {
            let g = shape(s);
            assert!(
                !g.vertices.is_empty()
                    && g.vertices.len() <= MAX_VERTICES as usize
                    && g.indices.len().is_multiple_of(3)
                    && g.indices.len() <= MAX_INDICES,
                "{s:?}"
            );
            assert!(
                g.vertices
                    .iter()
                    .all(|v| v.position.iter().all(|x| x.abs() <= 0.5 + 1e-6)),
                "{s:?}"
            );
            for t in g.indices.as_chunks::<3>().0 {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| g.vertices[i as usize]);
                let face = cross(sub(b.position, a.position), sub(c.position, a.position));
                assert!(
                    dot(face, add(add(a.normal, b.normal), c.normal)) >= 0.0,
                    "{s:?}"
                );
            }
            assert!(mesh_data(&g).is_some(), "{s:?}");
        }
        assert_eq!(shape(Shape::Sphere).vertices.len(), 21 * 33);
    }

    #[test]
    fn generated_triangles_are_kept_in_the_cube() {
        let text = "fn generate_vertex(index: u32, vertex_count: u32, inputs: ShaderInputs) -> MeshVertex { let slot = index % 3u; let x = select(-4.0, 0.4, slot == 1u); return MeshVertex(vec3<f32>(x, inputs.quantity, 0.0), vec3<f32>(0.0), vec2<f32>(x, 2.0)); }";
        let recipe = Recipe {
            shape: Shape::Sphere,
            generate: Some((text, 6)),
            deform: None,
            shade: None,
            prelude: PRELUDE,
        };
        let g = build(
            &recipe,
            &Inputs {
                quantity: Some(0.25),
                ..Default::default()
            },
        )
        .expect("builds");
        assert_eq!((g.vertices.len(), g.indices.len()), (6, 6));
        assert_eq!(g.vertices[0].position, [-0.5, 0.25, 0.0]);
        assert_eq!(g.vertices[0].normal, [0.0, 0.0, 1.0], "no direction: +z");
        assert_eq!(g.vertices[1].uv, [0.4, 1.0]);
        assert!(
            build(
                &Recipe {
                    generate: Some((text, 7)),
                    ..recipe
                },
                &Inputs::default()
            )
            .is_err(),
            "in threes"
        );
        assert!(
            build(
                &Recipe {
                    generate: Some((text, MAX_VERTICES + 3)),
                    ..recipe
                },
                &Inputs::default()
            )
            .is_err()
        );
    }

    #[test]
    fn a_deformation_moves_a_vertex_by_its_limit_at_most() {
        let text = "fn deform_vertex(vertex: MeshVertex, inputs: ShaderInputs) -> MeshVertex { return MeshVertex(vertex.position + vertex.normal * 3.0, vertex.normal, vertex.uv); }";
        let recipe = Recipe {
            shape: Shape::Sphere,
            generate: None,
            deform: Some((text, 0.25)),
            shade: None,
            prelude: PRELUDE,
        };
        let g = build(&recipe, &Inputs::default()).expect("builds");
        assert!((g.extent - 0.75).abs() < 1e-6);
        for v in &g.vertices {
            let r = dot(v.position, v.position).sqrt();
            assert!((r - 0.75).abs() < 1e-4, "{r}");
        }
        let nan = "fn deform_vertex(vertex: MeshVertex, inputs: ShaderInputs) -> MeshVertex { return MeshVertex(vertex.position / vec3<f32>(inputs.quantity), vertex.normal, vertex.uv); }";
        let g = build(
            &Recipe {
                deform: Some((nan, 0.5)),
                ..recipe
            },
            &Inputs::default(),
        )
        .expect("builds");
        let positions = |vs: &[MeshVertex]| vs.iter().map(|v| v.position).collect::<Vec<_>>();
        assert_eq!(
            positions(&g.vertices),
            positions(&shape(Shape::Sphere).vertices)
        );
    }

    /// A prepared mesh is the built one at every time, and knows whether it moves.
    #[test]
    fn a_prepared_mesh_is_the_built_one_at_each_time() {
        let generate = "fn generate_vertex(index: u32, vertex_count: u32, inputs: ShaderInputs) -> MeshVertex { let cell = index / 6u; let corner = index % 6u; let u = f32(cell % 8u + u32(corner == 1u || corner == 2u || corner == 4u)) / 8.0; let v = f32(cell / 8u + u32(corner == 2u || corner == 4u || corner == 5u)) / 4.0; let n = vec3<f32>(sin(v * 3.14) * cos(u * 6.28), cos(v * 3.14), sin(v * 3.14) * sin(u * 6.28)); return MeshVertex(n * 0.5, n, vec2<f32>(u, v)); }";
        let deform = "fn deform_vertex(vertex: MeshVertex, inputs: ShaderInputs) -> MeshVertex { return MeshVertex(vertex.position + vertex.normal * 0.04 * sin(vertex.position.y * 12.0 + inputs.time * 2.0), vertex.normal, vertex.uv); }";
        let shade = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(vec3<f32>(0.5 + 0.5 * sin(point.local_position.y * 22.0 + inputs.time)), 1.0); }";
        let recipe = Recipe {
            shape: Shape::Sphere,
            generate: Some((generate, 8 * 4 * 6)),
            deform: Some((deform, 0.24)),
            shade: Some(shade),
            prelude: PRELUDE,
        };
        let prepared = Prepared::new(&recipe, &Inputs::default()).expect("prepares");
        assert!(prepared.moves());
        for time in [0.0, 0.7, 3.1] {
            let inputs = Inputs {
                time,
                motion: true,
                ..Default::default()
            };
            assert_eq!(
                prepared.at(&inputs).expect("at a time"),
                build(&recipe, &inputs).expect("builds"),
                "{time}"
            );
        }
        let still = Recipe {
            deform: None,
            shade: Some(
                "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(point.normal, 1.0); }",
            ),
            ..recipe
        };
        assert!(
            !Prepared::new(&still, &Inputs::default())
                .expect("prepares")
                .moves()
        );
    }

    #[test]
    fn a_colour_stage_gives_every_vertex_a_colour_and_a_loop_is_stopped() {
        let text = "fn shade_mesh(point: MeshPoint, inputs: ShaderInputs) -> vec4<f32> { return vec4<f32>(abs(point.normal) * 2.0, 0.5); }";
        let recipe = Recipe {
            shape: Shape::Cuboid,
            generate: None,
            deform: None,
            shade: Some(text),
            prelude: PRELUDE,
        };
        let g = build(&recipe, &Inputs::default()).expect("builds");
        assert_eq!(g.colours.len(), g.vertices.len());
        assert!(
            g.colours
                .iter()
                .all(|c| c.iter().all(|x| (0.0..=1.0).contains(x)) && c[3] == 1.0)
        );
        let uv = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }";
        assert!(
            build(
                &Recipe {
                    shade: Some(uv),
                    ..recipe
                },
                &Inputs::default()
            )
            .is_ok(),
            "the Stage's own form"
        );
        let spin = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { var s = 0.0; loop { s += 1.0; if s < 0.0 { break; } } return vec4<f32>(s); }";
        let e = build(
            &Recipe {
                shade: Some(spin),
                ..recipe
            },
            &Inputs::default(),
        )
        .expect_err("out of fuel");
        assert!(e[0].message.contains("too many steps"), "{e:?}");
    }
}
