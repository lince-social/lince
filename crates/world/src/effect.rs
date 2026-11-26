//! Effects (F5; `04c` C8, `05g` §16): the check a user's shader passes before it may ever run, and
//! the bound on what one tile of it can cost.
//!
//! A user writes WGSL functions; the engine's own entry points call them, only ever inside an
//! effect slice that writes an effect image (or a deform job that writes a private vertex buffer),
//! never inside a scene, world or output pass. Before a program runs it passes this check, off the
//! frame path (Prep), with diagnostics for the editor:
//! - naga parses and validates it;
//! - the subset: no loop statement (WGSL has no recursion), at most 64 KiB of source, 2,048 lines
//!   and 64 functions; no entry point and no global resource (the engine gives the inputs);
//! - `shade` (and `deform`, if the program has one) with the signature of its mode;
//! - the expression bound: `ops(f)` = the expressions `f` evaluates, plus at each call site its
//!   callee's `ops`, the two arms of a branch counting as the larger one (the call graph is acyclic:
//!   one bottom-up pass); `ops_bound = ops(shade) + ops(deform)`, rejected past 4,096.
//!
//! Since there are no loops, data can only make a program cheaper than its bound, never dearer: the
//! worst case of a tile is known before its first run ([`tile_px`], [`worst_ns`]).

use naga::{Arena, Block, Expression, Function, Handle, Module, Statement, Type, TypeInner};

/// The subset's limits (`04c` C8).
pub const MAX_SOURCE_BYTES: usize = 64 << 10;
pub const MAX_LINES: usize = 2048;
pub const MAX_FUNCTIONS: usize = 64;
/// The expression bound a program may have at most.
pub const MAX_OPS: u32 = 4096;
/// One slice's worst case, ns, and a tile's largest area, px (`04c` C8).
pub const SLICE_WORST_NS: f64 = 2.0e6;
pub const TILE_MAX_PX: u64 = 256 * 256;

/// Where the user's function runs (`04c` C8, `05g` §16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectMode {
    /// Per pixel of the effect's image: `fn shade(uv: vec2<f32>, t: f32) -> vec4<f32>`.
    Flat,
    /// In a mesh's texture space, as its base colour and glow:
    /// `fn shade(uv: vec2<f32>, t: f32) -> vec4<f32>`.
    Albedo,
    /// Once per step of the engine's march (16, 32 or 64): `fn shade(p: vec3<f32>, t: f32) ->
    /// vec4<f32>`, colour and density at a point of the volume.
    Volume { steps: u32 },
}

impl EffectMode {
    /// Evaluations of `shade` per pixel.
    pub fn steps(self) -> u32 {
        match self {
            EffectMode::Volume { steps } => steps.clamp(1, 64),
            _ => 1,
        }
    }
}

/// A finding of the check, for the editor: its line and column in the source (from 1) when known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: String,
}

impl Diagnostic {
    fn at(span: Option<naga::Span>, source: &str, message: String) -> Diagnostic {
        let loc = span.filter(|s| s.is_defined()).map(|s| s.location(source));
        Diagnostic { line: loc.map(|l| l.line_number), column: loc.map(|l| l.line_position), message }
    }

    fn plain(message: impl Into<String>) -> Diagnostic {
        Diagnostic { line: None, column: None, message: message.into() }
    }
}

/// A program that passed the check.
#[derive(Debug)]
pub struct Checked {
    pub module: Module,
    pub info: naga::valid::ModuleInfo,
    pub mode: EffectMode,
    /// `ops(shade) + ops(deform)`.
    pub ops_bound: u32,
    pub shade: Handle<Function>,
    pub deform: Option<Handle<Function>>,
}

/// Checks `source` for `mode` (`04c` C8 "check (Prep)"). Every finding is reported, not only the
/// first, where the source parses.
pub fn check(source: &str, mode: EffectMode) -> Result<Checked, Vec<Diagnostic>> {
    let mut found = Vec::new();
    if source.len() > MAX_SOURCE_BYTES {
        found.push(Diagnostic::plain(format!("The shader is {} KiB; at most {} KiB.", source.len().div_ceil(1024), MAX_SOURCE_BYTES >> 10)));
    }
    let lines = source.lines().count();
    if lines > MAX_LINES {
        found.push(Diagnostic::plain(format!("The shader has {lines} lines; at most {MAX_LINES}.")));
    }
    if !found.is_empty() {
        return Err(found);
    }
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(m) => m,
        Err(e) => {
            let loc = e.location(source);
            return Err(vec![Diagnostic { line: loc.map(|l| l.line_number), column: loc.map(|l| l.line_position), message: e.message().to_string() }]);
        }
    };
    let info = match naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module) {
        Ok(info) => info,
        Err(e) => {
            let span = e.spans().next().map(|(s, _)| *s);
            return Err(vec![Diagnostic::at(span, source, e.as_inner().to_string())]);
        }
    };
    if module.functions.len() > MAX_FUNCTIONS {
        found.push(Diagnostic::plain(format!("The shader has {} functions; at most {MAX_FUNCTIONS}.", module.functions.len())));
    }
    for ep in &module.entry_points {
        found.push(Diagnostic::plain(format!("`{}` is an entry point: an effect is a function the engine calls (`shade`).", ep.name)));
    }
    for (h, g) in module.global_variables.iter() {
        if !matches!(g.space, naga::AddressSpace::Private) {
            let name = g.name.as_deref().unwrap_or("a global");
            found.push(Diagnostic::at(Some(module.global_variables.get_span(h)), source, format!("`{name}` is a resource: an effect reads only what the engine gives `shade`.")));
        }
    }
    let by_name = |name: &str| module.functions.iter().find(|(_, f)| f.name.as_deref() == Some(name)).map(|(h, _)| h);
    let shade = by_name("shade");
    let deform = by_name("deform");
    match shade {
        None => found.push(Diagnostic::plain("No `shade` function: the effect's colour comes from it.")),
        Some(h) => {
            let want = match mode {
                EffectMode::Volume { .. } => "fn shade(p: vec3<f32>, t: f32) -> vec4<f32>",
                _ => "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32>",
            };
            let point = if matches!(mode, EffectMode::Volume { .. }) { 3 } else { 2 };
            if !signature(&module.types, &module.functions[h], &[Shape::Vec(point), Shape::Scalar], Shape::Vec(4)) {
                found.push(Diagnostic::at(Some(module.functions.get_span(h)), source, format!("`shade` must be `{want}`.")));
            }
        }
    }
    if let Some(h) = deform
        && !signature(&module.types, &module.functions[h], &[Shape::Vec(3), Shape::Scalar], Shape::Vec(3))
    {
        found.push(Diagnostic::at(Some(module.functions.get_span(h)), source, "`deform` must be `fn deform(p: vec3<f32>, t: f32) -> vec3<f32>`.".to_string()));
    }
    // Loops, and each function's bound, callees first (the call graph is acyclic: at most as many
    // passes as functions, each finishing the functions whose callees are done).
    let n_fns = module.functions.len();
    let mut ops: Vec<Option<u32>> = vec![None; n_fns];
    for _ in 0..n_fns {
        for (h, f) in module.functions.iter() {
            if ops[h.index()].is_some() || !callees(&f.body).iter().all(|c| ops.get(c.index()).is_some_and(Option::is_some)) {
                continue;
            }
            let done: Vec<u32> = ops.iter().map(|o| o.unwrap_or(0)).collect();
            let mut loops = Vec::new();
            ops[h.index()] = Some(block_ops(&f.body, &done, &mut loops).saturating_add(unemitted(&f.expressions)));
            for span in loops {
                let name = f.name.as_deref().unwrap_or("a function");
                found.push(Diagnostic::at(Some(span), source, format!("A loop in `{name}`: effects have no loops, so their cost is known before they run.")));
            }
        }
    }
    let ops: Vec<u32> = ops.iter().map(|o| o.unwrap_or(MAX_OPS + 1)).collect();
    let ops_bound = shade.map_or(0, |h| ops[h.index()]).saturating_add(deform.map_or(0, |h| ops[h.index()]));
    if ops_bound > MAX_OPS {
        found.push(Diagnostic::plain(format!("The shader evaluates up to {ops_bound} expressions a pixel; at most {MAX_OPS}.")));
    }
    match (found.is_empty(), shade) {
        (true, Some(shade)) => Ok(Checked { module, info, mode, ops_bound, shade, deform }),
        _ => Err(found),
    }
}

/// The shape of an argument or a result.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Scalar,
    Vec(u8),
}

/// Whether `f` takes `args` and returns `ret`, all of `f32`.
fn signature(types: &naga::UniqueArena<Type>, f: &Function, args: &[Shape], ret: Shape) -> bool {
    let shape = |ty: Handle<Type>| match types[ty].inner {
        TypeInner::Scalar(s) if s == naga::Scalar::F32 => Some(Shape::Scalar),
        TypeInner::Vector { size, scalar } if scalar == naga::Scalar::F32 => Some(Shape::Vec(size as u8)),
        _ => None,
    };
    f.arguments.len() == args.len() && f.arguments.iter().zip(args).all(|(a, &s)| shape(a.ty) == Some(s)) && f.result.as_ref().is_some_and(|r| shape(r.ty) == Some(ret))
}

/// The functions `block` calls, at any depth of its statements.
fn callees(block: &Block) -> Vec<Handle<Function>> {
    let mut out = Vec::new();
    for stmt in block.iter() {
        match stmt {
            Statement::Call { function, .. } => out.push(*function),
            Statement::Block(b) => out.extend(callees(b)),
            Statement::If { accept, reject, .. } => {
                out.extend(callees(accept));
                out.extend(callees(reject));
            }
            Statement::Switch { cases, .. } => cases.iter().for_each(|c| out.extend(callees(&c.body))),
            Statement::Loop { body, continuing, .. } => {
                out.extend(callees(body));
                out.extend(callees(continuing));
            }
            _ => {}
        }
    }
    out
}

/// Expressions a function holds that no `Emit` statement evaluates (constants, arguments, local
/// variables' pointers, call results): counted once each, wherever they are used.
fn unemitted(exprs: &Arena<Expression>) -> u32 {
    exprs.iter().filter(|(_, e)| matches!(e, Expression::Literal(_) | Expression::Constant(_) | Expression::Override(_) | Expression::ZeroValue(_) | Expression::FunctionArgument(_) | Expression::GlobalVariable(_) | Expression::LocalVariable(_) | Expression::CallResult(_))).count() as u32
}

/// The expressions `block` evaluates at most: each `Emit`'s range, at each call its callee's bound
/// (`ops`, by function index) and one for the call, the larger arm of each branch. Loops are
/// recorded in `loops` (their spans).
fn block_ops(block: &Block, ops: &[u32], loops: &mut Vec<naga::Span>) -> u32 {
    let mut n = 0u32;
    for (stmt, span) in block.span_iter() {
        let k = match stmt {
            Statement::Emit(range) => range.clone().count() as u32,
            Statement::Block(b) => block_ops(b, ops, loops),
            Statement::If { accept, reject, .. } => 1u32.saturating_add(block_ops(accept, ops, loops).max(block_ops(reject, ops, loops))),
            Statement::Switch { cases, .. } => 1u32.saturating_add(cases.iter().map(|c| block_ops(&c.body, ops, loops)).max().unwrap_or(0)),
            Statement::Loop { body, continuing, .. } => {
                loops.push(*span);
                block_ops(body, ops, loops).saturating_add(block_ops(continuing, ops, loops))
            }
            Statement::Call { function, .. } => 1u32.saturating_add(ops.get(function.index()).copied().unwrap_or(MAX_OPS + 1)),
            _ => 1,
        };
        n = n.saturating_add(k);
    }
    n
}

/// A tile's largest area for a program of `ops_bound` in `mode`, px: as large as fits one slice's
/// worst case (2 ms) at `ns_per_op` per evaluated expression and pixel (U13, from the calibration),
/// at most 256 × 256, at least one pixel.
pub fn tile_px(ops_bound: u32, mode: EffectMode, ns_per_op: f64) -> u64 {
    let per_px = mode.steps() as f64 * ops_bound.max(1) as f64 * ns_per_op.max(1e-6);
    ((SLICE_WORST_NS / per_px) as u64).clamp(1, TILE_MAX_PX)
}

/// A tile's worst case, ns: its pixels × the steps × the bound × U13 (`04c` C8).
pub fn worst_ns(px: u64, ops_bound: u32, mode: EffectMode, ns_per_op: f64) -> f64 {
    px as f64 * mode.steps() as f64 * ops_bound as f64 * ns_per_op
}

#[cfg(test)]
mod tests {
    use super::*;

    const RINGS: &str = "
fn ring(d: f32, t: f32) -> f32 {
    return 0.5 + 0.5 * sin(d * 40.0 - t * 3.0);
}

fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {
    let d = length(uv - vec2<f32>(0.5, 0.5));
    var c = vec3<f32>(ring(d, t), 0.2, 1.0 - ring(d, t));
    if d > 0.5 {
        c = vec3<f32>(0.0);
    } else {
        c = c * (1.0 - d);
    }
    return vec4<f32>(c, 1.0);
}
";

    #[test]
    fn a_small_flat_effect_passes_with_its_bound() {
        let c = check(RINGS, EffectMode::Flat).expect("passes");
        assert!(c.deform.is_none());
        // `shade` counts `ring` twice (two call sites) and the larger arm of its branch.
        assert!(c.ops_bound > 20 && c.ops_bound < 200, "{}", c.ops_bound);
        let ring_alone = check("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }", EffectMode::Flat).expect("passes").ops_bound;
        assert!(ring_alone < c.ops_bound);
    }

    #[test]
    fn a_loop_is_refused_with_its_line() {
        let src = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var s = 0.0;\n    for (var i = 0; i < 4; i++) {\n        s += uv.x;\n    }\n    return vec4<f32>(s);\n}\n";
        let e = check(src, EffectMode::Flat).expect_err("a loop");
        let d = e.iter().find(|d| d.message.contains("loop")).expect("the loop's finding");
        assert_eq!(d.line, Some(3), "{e:?}");
    }

    #[test]
    fn the_subset_and_the_signature_are_checked() {
        // No shade.
        assert!(check("fn other(x: f32) -> f32 { return x; }", EffectMode::Flat).is_err_and(|e| e.iter().any(|d| d.message.contains("`shade`"))));
        // The wrong signature for a volume.
        let flat = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }";
        assert!(check(flat, EffectMode::Volume { steps: 32 }).is_err_and(|e| e.iter().any(|d| d.message.contains("vec3<f32>"))));
        // A resource and an entry point.
        let res = "@group(0) @binding(0) var<storage, read> secret: array<f32>;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(secret[0]); }\nfn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }";
        let e = check(res, EffectMode::Flat).expect_err("a resource and an entry point");
        assert!(e.iter().any(|d| d.message.contains("resource")) && e.iter().any(|d| d.message.contains("entry point")), "{e:?}");
        // A parse error has its line.
        let e = check("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv, t, 1.0) * ;\n}", EffectMode::Flat).expect_err("a parse error");
        assert_eq!(e[0].line, Some(2), "{e:?}");
        // Too long.
        let long = format!("{}\n{flat}", "// .\n".repeat(MAX_LINES));
        assert!(check(&long, EffectMode::Flat).is_err_and(|e| e[0].message.contains("lines")));
    }

    #[test]
    fn a_program_past_the_bound_is_refused() {
        // Each level calls the one below twice: 2^13 calls of `leaf` from `shade`.
        let mut src = String::from("fn f0(x: f32) -> f32 { return x * 1.0001 + 0.5; }\n");
        for k in 1..=13 {
            src.push_str(&format!("fn f{k}(x: f32) -> f32 {{ return f{p}(x) + f{p}(x * 0.5); }}\n", p = k - 1));
        }
        src.push_str("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(f13(uv.x)); }\n");
        let e = check(&src, EffectMode::Flat).expect_err("past the bound");
        assert!(e.iter().any(|d| d.message.contains("expressions")), "{e:?}");
    }

    #[test]
    fn a_function_declared_after_its_caller_counts_in_full() {
        let before = "fn heavy(x: f32) -> f32 { return sin(x) * cos(x) + sqrt(abs(x)) * exp(-x * x) + x * x * x; }\nfn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(heavy(uv.x)); }";
        let after = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(heavy(uv.x)); }\nfn heavy(x: f32) -> f32 { return sin(x) * cos(x) + sqrt(abs(x)) * exp(-x * x) + x * x * x; }";
        let (a, b) = (check(before, EffectMode::Flat).expect("passes").ops_bound, check(after, EffectMode::Flat).expect("passes").ops_bound);
        assert_eq!(a, b, "the order of declarations changes nothing");
        assert!(a > 15, "the callee's expressions count: {a}");
    }

    #[test]
    fn deform_counts_in_the_bound() {
        let with = format!("{RINGS}\nfn deform(p: vec3<f32>, t: f32) -> vec3<f32> {{ return p + vec3<f32>(0.0, 0.0, sin(t + p.x)); }}\n");
        let a = check(RINGS, EffectMode::Albedo).expect("passes").ops_bound;
        let b = check(&with, EffectMode::Albedo).expect("passes");
        assert!(b.deform.is_some() && b.ops_bound > a);
    }

    #[test]
    fn a_tile_fits_two_milliseconds_at_its_worst() {
        let u13 = 0.01;
        // A cheap flat effect: the largest tile.
        assert_eq!(tile_px(16, EffectMode::Flat, u13), TILE_MAX_PX);
        // The dearest volume: a tile whose worst case is at most 2 ms.
        let px = tile_px(MAX_OPS, EffectMode::Volume { steps: 64 }, u13);
        assert!(px < TILE_MAX_PX && px > 0);
        assert!(worst_ns(px, MAX_OPS, EffectMode::Volume { steps: 64 }, u13) <= SLICE_WORST_NS);
        assert!(worst_ns(px + 1, MAX_OPS, EffectMode::Volume { steps: 64 }, u13) > SLICE_WORST_NS * 0.999);
    }
}
