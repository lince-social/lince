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

/// The volume mode's tile program: called by the Stage only behind its gate of unvalidated GPU
/// paths (the Stage's DR-93); [`program`] below still refuses a volume.
pub mod volume;

/// A user's function evaluated on the CPU, and the mesh mode's geometry made with it (the
/// Stage's DR-104): no GPU code; the Program calls them only behind the gate `mesh-effect`.
pub mod eval;
pub mod mesh;

/// A tile program whose `shade` takes the effect's numeric readings (the Stage's DR-113):
/// called by the Stage only behind its gate of unvalidated GPU paths; [`check`] and [`program`]
/// below still refuse such a `shade`.
pub mod inputs;
pub mod trail;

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
        Diagnostic {
            line: loc.map(|l| l.line_number),
            column: loc.map(|l| l.line_position),
            message,
        }
    }

    fn plain(message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            line: None,
            column: None,
            message: message.into(),
        }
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
    /// Whether `shade` reads its time argument: a program that does not draws the same image at any
    /// time, so the Stage draws it once (no work at rest).
    pub uses_time: bool,
    /// Whether `shade` takes the numeric readings after its point and time (`inputs`): only ever
    /// true from [`inputs::check`].
    pub takes_inputs: bool,
}

/// Checks `source` for `mode` (`04c` C8 "check (Prep)"). Every finding is reported, not only the
/// first, where the source parses.
pub fn check(source: &str, mode: EffectMode) -> Result<Checked, Vec<Diagnostic>> {
    check_shade(source, mode, false)
}

/// [`check`], and with `inputs_allowed` a `shade` that takes the numeric readings after its
/// point and time passes too ([`inputs::SIGNATURE_FLAT`]).
fn check_shade(
    source: &str,
    mode: EffectMode,
    inputs_allowed: bool,
) -> Result<Checked, Vec<Diagnostic>> {
    let mut takes_inputs = false;
    let mut found = Vec::new();
    if source.len() > MAX_SOURCE_BYTES {
        found.push(Diagnostic::plain(format!(
            "The shader is {} KiB; at most {} KiB.",
            source.len().div_ceil(1024),
            MAX_SOURCE_BYTES >> 10
        )));
    }
    let lines = source.lines().count();
    if lines > MAX_LINES {
        found.push(Diagnostic::plain(format!(
            "The shader has {lines} lines; at most {MAX_LINES}."
        )));
    }
    if !found.is_empty() {
        return Err(found);
    }
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(m) => m,
        Err(e) => {
            let loc = e.location(source);
            return Err(vec![Diagnostic {
                line: loc.map(|l| l.line_number),
                column: loc.map(|l| l.line_position),
                message: e.message().to_string(),
            }]);
        }
    };
    let info = match naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    {
        Ok(info) => info,
        Err(e) => {
            let span = e.spans().next().map(|(s, _)| *s);
            return Err(vec![Diagnostic::at(span, source, e.as_inner().to_string())]);
        }
    };
    if module.functions.len() > MAX_FUNCTIONS {
        found.push(Diagnostic::plain(format!(
            "The shader has {} functions; at most {MAX_FUNCTIONS}.",
            module.functions.len()
        )));
    }
    for ep in &module.entry_points {
        found.push(Diagnostic::plain(format!(
            "`{}` is an entry point: an effect is a function the engine calls (`shade`).",
            ep.name
        )));
    }
    for (h, g) in module.global_variables.iter() {
        if !matches!(g.space, naga::AddressSpace::Private) {
            let name = g.name.as_deref().unwrap_or("a global");
            found.push(Diagnostic::at(
                Some(module.global_variables.get_span(h)),
                source,
                format!(
                    "`{name}` is a resource: an effect reads only what the engine gives `shade`."
                ),
            ));
        }
    }
    let by_name = |name: &str| {
        module
            .functions
            .iter()
            .find(|(_, f)| f.name.as_deref() == Some(name))
            .map(|(h, _)| h)
    };
    let shade = by_name("shade");
    let deform = by_name("deform");
    match shade {
        None => found.push(Diagnostic::plain(
            "No `shade` function: the effect's colour comes from it.",
        )),
        Some(h) => {
            let want = match mode {
                EffectMode::Volume { .. } => "fn shade(p: vec3<f32>, t: f32) -> vec4<f32>",
                _ => "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32>",
            };
            let point = if matches!(mode, EffectMode::Volume { .. }) {
                3
            } else {
                2
            };
            takes_inputs =
                inputs_allowed && inputs::signature(&module.types, &module.functions[h], point);
            if !takes_inputs
                && !signature(
                    &module.types,
                    &module.functions[h],
                    &[Shape::Vec(point), Shape::Scalar],
                    Shape::Vec(4),
                )
            {
                found.push(Diagnostic::at(
                    Some(module.functions.get_span(h)),
                    source,
                    format!("`shade` must be `{want}`."),
                ));
            }
        }
    }
    if let Some(h) = deform
        && !signature(
            &module.types,
            &module.functions[h],
            &[Shape::Vec(3), Shape::Scalar],
            Shape::Vec(3),
        )
    {
        found.push(Diagnostic::at(
            Some(module.functions.get_span(h)),
            source,
            "`deform` must be `fn deform(p: vec3<f32>, t: f32) -> vec3<f32>`.".to_string(),
        ));
    }
    let n_fns = module.functions.len();
    let mut ops: Vec<Option<u32>> = vec![None; n_fns];
    for _ in 0..n_fns {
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
            for span in loops {
                let name = f.name.as_deref().unwrap_or("a function");
                found.push(Diagnostic::at(Some(span), source, format!("A loop in `{name}`: effects have no loops, so their cost is known before they run.")));
            }
        }
    }
    let ops: Vec<u32> = ops.iter().map(|o| o.unwrap_or(MAX_OPS + 1)).collect();
    let ops_bound = shade
        .map_or(0, |h| ops[h.index()])
        .saturating_add(deform.map_or(0, |h| ops[h.index()]));
    if ops_bound > MAX_OPS {
        found.push(Diagnostic::plain(format!(
            "The shader evaluates up to {ops_bound} expressions a pixel; at most {MAX_OPS}."
        )));
    }
    match (found.is_empty(), shade) {
        (true, Some(shade)) => {
            let f = &module.functions[shade];
            let uses_time = f.expressions.iter().any(|(h, e)| {
                matches!(e, Expression::FunctionArgument(1)) && info[shade][h].ref_count > 0
            });
            Ok(Checked {
                module,
                info,
                mode,
                ops_bound,
                shade,
                deform,
                uses_time,
                takes_inputs,
            })
        }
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
        TypeInner::Vector { size, scalar } if scalar == naga::Scalar::F32 => {
            Some(Shape::Vec(size as u8))
        }
        _ => None,
    };
    f.arguments.len() == args.len()
        && f.arguments
            .iter()
            .zip(args)
            .all(|(a, &s)| shape(a.ty) == Some(s))
        && f.result.as_ref().is_some_and(|r| shape(r.ty) == Some(ret))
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
            Statement::Switch { cases, .. } => {
                cases.iter().for_each(|c| out.extend(callees(&c.body)))
            }
            Statement::Loop {
                body, continuing, ..
            } => {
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
    exprs
        .iter()
        .filter(|(_, e)| {
            matches!(
                e,
                Expression::Literal(_)
                    | Expression::Constant(_)
                    | Expression::Override(_)
                    | Expression::ZeroValue(_)
                    | Expression::FunctionArgument(_)
                    | Expression::GlobalVariable(_)
                    | Expression::LocalVariable(_)
                    | Expression::CallResult(_)
            )
        })
        .count() as u32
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
            Statement::If { accept, reject, .. } => 1u32
                .saturating_add(block_ops(accept, ops, loops).max(block_ops(reject, ops, loops))),
            Statement::Switch { cases, .. } => 1u32.saturating_add(
                cases
                    .iter()
                    .map(|c| block_ops(&c.body, ops, loops))
                    .max()
                    .unwrap_or(0),
            ),
            Statement::Loop {
                body, continuing, ..
            } => {
                loops.push(*span);
                block_ops(body, ops, loops).saturating_add(block_ops(continuing, ops, loops))
            }
            Statement::Call { function, .. } => {
                1u32.saturating_add(ops.get(function.index()).copied().unwrap_or(MAX_OPS + 1))
            }
            _ => 1,
        };
        n = n.saturating_add(k);
    }
    n
}

/// The engine's inputs to one tile of an effect slice (`04c` C8), pushed as immediates (16 bytes):
/// the effect image's size and the time. Its WGSL twin is `LinceTile` in [`TILE_WGSL`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EffectTileGpu {
    /// The effect image's size, px.
    pub image: [f32; 2],
    /// Seconds since the effect view started, wrapped by the Stage.
    pub t: f32,
    pub _pad: f32,
}

/// The engine's part of a flat or albedo program, after the user's functions: a full-image
/// triangle (the Stage's scissor keeps a tile's pixels) and a fragment entry that calls `shade` at
/// the pixel's centre in the image's 0–1 coordinates, replaces a NaN by 0, clamps to 0–1 and writes
/// the colour premultiplied. Its names start with `lince_`/`Lince` (a user's that collide are
/// reported by [`program`]).
pub const TILE_WGSL: &str = r#"
// ── the engine's (04c C8): one tile of an effect slice ──
struct LinceTile {
    image: vec2<f32>,
    t: f32,
    pad: f32,
}

var<immediate> lince_tile: LinceTile;

@vertex
fn lince_vs(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn lince_fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let raw = shade(frag.xy / lince_tile.image, lince_tile.t);
    let c = clamp(select(vec4<f32>(0.0), raw, raw == raw), vec4<f32>(0.0), vec4<f32>(1.0));
    return vec4<f32>(c.rgb * c.a, c.a);
}
"#;

/// The engine's entry points of a tile program ([`TILE_WGSL`]).
pub const TILE_VERTEX: &str = "lince_vs";
pub const TILE_FRAGMENT: &str = "lince_fs";

/// A program the engine runs (W-77): the WGSL for the Stage's naga to translate, the user's
/// functions followed by the engine's entry points; its expression bound; whether `shade` reads
/// its time.
#[derive(Clone, Debug)]
pub struct Program {
    pub wgsl: String,
    pub ops_bound: u32,
    pub uses_time: bool,
    /// Whether its tile's immediates are the 80 bytes of [`inputs::EffectInputsTileGpu`] (its
    /// `shade` takes the numeric readings) instead of [`EffectTileGpu`]'s 16.
    pub inputs: bool,
}

/// The program the engine runs for `source` in `mode`, as WGSL for the Stage's naga to translate:
/// the user's functions, checked ([`check`]), then the engine's entry points ([`TILE_WGSL`]),
/// validated whole with immediates (the Stage's capability). Diagnostics as `check`'s; the user's
/// lines keep their numbers (the engine's come after them). Flat and albedo only: a volume is
/// marched by the engine against the world layer's depth, not built yet.
pub fn program(source: &str, mode: EffectMode) -> Result<Program, Vec<Diagnostic>> {
    if matches!(mode, EffectMode::Volume { .. }) {
        return Err(vec![Diagnostic::plain(
            "Volume effects are not available yet.",
        )]);
    }
    let checked = check(source, mode)?;
    let wrapped = format!("{source}\n{TILE_WGSL}");
    let module = naga::front::wgsl::parse_str(&wrapped).map_err(|e| {
        let at = e
            .location(&wrapped)
            .filter(|l| l.line_number as usize <= source.lines().count());
        vec![Diagnostic {
            line: at.map(|l| l.line_number),
            column: at.map(|l| l.line_position),
            message: format!(
                "{} (names starting with `lince_` or `Lince` are the engine's)",
                e.message()
            ),
        }]
    })?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::IMMEDIATES,
    )
    .validate(&module)
    .map_err(|e| {
        vec![Diagnostic::plain(format!(
            "The program with the engine's entry points does not validate: {}",
            e.as_inner()
        ))]
    })?;
    Ok(Program {
        wgsl: wrapped,
        ops_bound: checked.ops_bound,
        uses_time: checked.uses_time,
        inputs: false,
    })
}

/// What the parts of an effect slice cost at most on a device, at its lowest clock (`04c` C8; the
/// Stage's DW-28): `ns_per_op` per evaluated expression and pixel (U13); `ns_per_px` that every
/// pixel pays whatever its program (rasterising and writing it); `ns_per_tile` per tile (its
/// scissor and draw); `ns_per_draw` per image a slice draws into (its start and finish and one
/// rendering instance). From the device's calibration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileCost {
    pub ns_per_op: f64,
    pub ns_per_px: f64,
    pub ns_per_tile: f64,
    pub ns_per_draw: f64,
    /// A tile counts as at least this many pixels: one with fewer leaves the GPU's units idle and
    /// takes about as long (an image's thin edge tiles took longer than their pixels' share).
    pub min_px: f64,
}

impl TileCost {
    /// A device never calibrated: this GPU's figures at its lowest clock ([`TileCost::INTEL_TGL_GT2`])
    /// half again, a small integrated GPU's worst being what is known.
    pub const UNCALIBRATED: TileCost = TileCost {
        ns_per_op: 1.6e-2,
        ns_per_px: 1.3,
        ns_per_tile: 4_500.0,
        ns_per_draw: 100_000.0,
        min_px: 16_384.0,
    };

    /// Intel Iris Xe (TGL GT2) at its lowest clock, 100 MHz (the Stage's DW-28, 26 November: the
    /// worst of three runs of renders after the GPU idled, rounded up): U13 1.05 × 10⁻² ns (measured
    /// 6.9–10.2 × 10⁻³), a pixel 0.85 ns (0.80), a tile 3 µs (2.0–3.0), an image in a slice 65 µs
    /// (59–62); a tile at least 8,192 pixels (96 units × 7 threads × 8 lanes in flight, rounded up).
    pub const INTEL_TGL_GT2: TileCost = TileCost {
        ns_per_op: 1.05e-2,
        ns_per_px: 0.85,
        ns_per_tile: 3_000.0,
        ns_per_draw: 65_000.0,
        min_px: 8_192.0,
    };

    /// One pixel of a program of `ops_bound` in `mode` at most, ns.
    pub fn per_px(self, ops_bound: u32, mode: EffectMode) -> f64 {
        self.ns_per_px.max(0.0)
            + mode.steps() as f64 * ops_bound.max(1) as f64 * self.ns_per_op.max(1e-6)
    }
}

/// A tile's largest area for a program of `ops_bound` in `mode`, px: as large as fits one slice's
/// worst case (2 ms) alone — the image's start and finish, the tile's own cost and its pixels — at
/// `cost`, at most 256 × 256, at least one pixel.
pub fn tile_px(ops_bound: u32, mode: EffectMode, cost: TileCost) -> u64 {
    let left = SLICE_WORST_NS - cost.ns_per_draw.max(0.0) - cost.ns_per_tile.max(0.0);
    ((left.max(0.0) / cost.per_px(ops_bound, mode)) as u64).clamp(1, TILE_MAX_PX)
}

/// A tile's worst case, ns: its own cost and its pixels — at least `min_px` — × what a pixel costs
/// at most (`04c` C8: the steps × the bound × U13, plus the pixel's own write). A slice adds
/// `ns_per_draw` per image.
pub fn worst_ns(px: u64, ops_bound: u32, mode: EffectMode, cost: TileCost) -> f64 {
    cost.ns_per_tile.max(0.0)
        + (px as f64).max(cost.min_px.clamp(0.0, TILE_MAX_PX as f64)) * cost.per_px(ops_bound, mode)
}

/// Whether a program of `ops_bound` in `mode` can run within one slice's worst case at all on a
/// device of `cost`: its smallest slice — an image's fixed part and one tile of `min_px` — fits 2 ms.
/// A flat or albedo program within [`MAX_OPS`] always does on the devices known; the Stage refuses
/// one that does not (a volume's steps × operations will need their own bound).
pub fn fits(ops_bound: u32, mode: EffectMode, cost: TileCost) -> bool {
    cost.ns_per_draw.max(0.0) + worst_ns(1, ops_bound, mode, cost) <= SLICE_WORST_NS
}

/// The side of the square tiles a program whose tiles may hold `tile_px` pixels is drawn in: the
/// largest whole side whose square fits, at least 1, at most 256.
pub fn tile_side(tile_px: u64) -> u32 {
    ((tile_px.min(TILE_MAX_PX) as f64).sqrt().floor() as u32).clamp(1, 256)
}

/// The tiles of an image of `size` for tiles of at most `side` a side, balanced — as many columns
/// and rows as `side` needs, the image shared evenly among them, so no tile is a thin edge strip:
/// `(columns, rows, tile width, tile height)` (each at most `side`).
pub fn tile_grid(size: [u32; 2], side: u32) -> (u32, u32, u32, u32) {
    let side = side.max(1);
    let (cols, rows) = (size[0].div_ceil(side), size[1].div_ceil(side));
    let tw = if cols > 0 { size[0].div_ceil(cols) } else { 0 };
    let th = if rows > 0 { size[1].div_ceil(rows) } else { 0 };
    (cols, rows, tw, th)
}

/// Tile `i` of an image of `size` cut into the balanced tiles of [`tile_grid`] in rows, `[x, y, w,
/// h]` (the last column and row at most a few pixels narrower); `None` past the last tile. The
/// count is [`tile_count`].
pub fn tile_at(size: [u32; 2], side: u32, i: u32) -> Option<[u32; 4]> {
    let (cols, rows, tw, th) = tile_grid(size, side);
    let (cx, cy) = (i.checked_rem(cols)?, i.checked_div(cols)?);
    if cy >= rows {
        return None;
    }
    let (x, y) = (cx.checked_mul(tw)?, cy.checked_mul(th)?);
    if x >= size[0] || y >= size[1] {
        return None;
    }
    Some([x, y, tw.min(size[0] - x), th.min(size[1] - y)])
}

/// How many tiles an image of `size` has for tiles of at most `side` a side.
pub fn tile_count(size: [u32; 2], side: u32) -> u32 {
    let (cols, rows, _, _) = tile_grid(size, side);
    cols.saturating_mul(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_wraps_a_checked_shade_and_reports_the_engines_names() {
        let ok = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv.x, uv.y, t, 1.0); }";
        let p = program(ok, EffectMode::Flat).expect("wraps");
        assert!(
            p.wgsl.starts_with(ok) && p.wgsl.contains("fn lince_fs"),
            "the user's lines first"
        );
        assert_eq!(p.ops_bound, check(ok, EffectMode::Flat).unwrap().ops_bound);
        assert!(p.uses_time);
        let clash = "fn lince_vs() -> f32 { return 1.0; }\nfn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(lince_vs()); }";
        let found = program(clash, EffectMode::Flat).expect_err("a clash");
        assert!(found[0].message.contains("engine's"), "{found:?}");
        let looped = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    loop { break; }\n    return vec4<f32>(1.0);\n}";
        assert!(program(looped, EffectMode::Flat).is_err());
        assert!(
            program(ok, EffectMode::Volume { steps: 16 }).is_err(),
            "volumes are not built yet"
        );
    }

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
        assert!(c.ops_bound > 20 && c.ops_bound < 200, "{}", c.ops_bound);
        let ring_alone = check(
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }",
            EffectMode::Flat,
        )
        .expect("passes")
        .ops_bound;
        assert!(ring_alone < c.ops_bound);
    }

    #[test]
    fn a_loop_is_refused_with_its_line() {
        let src = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    var s = 0.0;\n    for (var i = 0; i < 4; i++) {\n        s += uv.x;\n    }\n    return vec4<f32>(s);\n}\n";
        let e = check(src, EffectMode::Flat).expect_err("a loop");
        let d = e
            .iter()
            .find(|d| d.message.contains("loop"))
            .expect("the loop's finding");
        assert_eq!(d.line, Some(3), "{e:?}");
    }

    #[test]
    fn the_subset_and_the_signature_are_checked() {
        assert!(
            check("fn other(x: f32) -> f32 { return x; }", EffectMode::Flat)
                .is_err_and(|e| e.iter().any(|d| d.message.contains("`shade`")))
        );
        let flat = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, t, 1.0); }";
        assert!(
            check(flat, EffectMode::Volume { steps: 32 })
                .is_err_and(|e| e.iter().any(|d| d.message.contains("vec3<f32>")))
        );
        let res = "@group(0) @binding(0) var<storage, read> secret: array<f32>;\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(secret[0]); }\nfn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(1.0); }";
        let e = check(res, EffectMode::Flat).expect_err("a resource and an entry point");
        assert!(
            e.iter().any(|d| d.message.contains("resource"))
                && e.iter().any(|d| d.message.contains("entry point")),
            "{e:?}"
        );
        let e = check("fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv, t, 1.0) * ;\n}", EffectMode::Flat).expect_err("a parse error");
        assert_eq!(e[0].line, Some(2), "{e:?}");
        let long = format!("{}\n{flat}", "// .\n".repeat(MAX_LINES));
        assert!(check(&long, EffectMode::Flat).is_err_and(|e| e[0].message.contains("lines")));
    }

    #[test]
    fn a_program_past_the_bound_is_refused() {
        let mut src = String::from("fn f0(x: f32) -> f32 { return x * 1.0001 + 0.5; }\n");
        for k in 1..=13 {
            src.push_str(&format!(
                "fn f{k}(x: f32) -> f32 {{ return f{p}(x) + f{p}(x * 0.5); }}\n",
                p = k - 1
            ));
        }
        src.push_str(
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(f13(uv.x)); }\n",
        );
        let e = check(&src, EffectMode::Flat).expect_err("past the bound");
        assert!(e.iter().any(|d| d.message.contains("expressions")), "{e:?}");
    }

    #[test]
    fn a_function_declared_after_its_caller_counts_in_full() {
        let before = "fn heavy(x: f32) -> f32 { return sin(x) * cos(x) + sqrt(abs(x)) * exp(-x * x) + x * x * x; }\nfn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(heavy(uv.x)); }";
        let after = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(heavy(uv.x)); }\nfn heavy(x: f32) -> f32 { return sin(x) * cos(x) + sqrt(abs(x)) * exp(-x * x) + x * x * x; }";
        let (a, b) = (
            check(before, EffectMode::Flat).expect("passes").ops_bound,
            check(after, EffectMode::Flat).expect("passes").ops_bound,
        );
        assert_eq!(a, b, "the order of declarations changes nothing");
        assert!(a > 15, "the callee's expressions count: {a}");
    }

    #[test]
    fn deform_counts_in_the_bound() {
        let with = format!(
            "{RINGS}\nfn deform(p: vec3<f32>, t: f32) -> vec3<f32> {{ return p + vec3<f32>(0.0, 0.0, sin(t + p.x)); }}\n"
        );
        let a = check(RINGS, EffectMode::Albedo).expect("passes").ops_bound;
        let b = check(&with, EffectMode::Albedo).expect("passes");
        assert!(b.deform.is_some() && b.ops_bound > a);
    }

    #[test]
    fn a_tile_fits_two_milliseconds_at_its_worst() {
        for cost in [
            TileCost::INTEL_TGL_GT2,
            TileCost::UNCALIBRATED,
            TileCost {
                ns_per_op: 0.01,
                ns_per_px: 0.6,
                ns_per_tile: 0.0,
                ns_per_draw: 0.0,
                min_px: 0.0,
            },
        ] {
            assert_eq!(tile_px(16, EffectMode::Flat, cost), TILE_MAX_PX);
            for mode in [EffectMode::Flat, EffectMode::Albedo] {
                let px = tile_px(MAX_OPS, mode, cost);
                assert!(px < TILE_MAX_PX && px > 0);
                assert!(cost.ns_per_draw + worst_ns(px, MAX_OPS, mode, cost) <= SLICE_WORST_NS);
                assert!(
                    cost.ns_per_draw + worst_ns(px + 1, MAX_OPS, mode, cost)
                        > SLICE_WORST_NS * 0.999
                );
            }
            assert!(worst_ns(1000, 1, EffectMode::Flat, cost) >= 600.0);
            assert_eq!(
                worst_ns(1, MAX_OPS, EffectMode::Flat, cost),
                worst_ns((cost.min_px as u64).max(1), MAX_OPS, EffectMode::Flat, cost)
            );
            assert!(fits(MAX_OPS, EffectMode::Flat, cost));
            assert!(!fits(MAX_OPS, EffectMode::Volume { steps: 64 }, cost) || cost.min_px == 0.0);
        }
        assert!(tile_px(3208, EffectMode::Flat, TileCost::INTEL_TGL_GT2) < TILE_MAX_PX);
    }

    #[test]
    fn a_program_that_never_reads_its_time_is_known() {
        let still =
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.5, 1.0); }";
        assert!(!program(still, EffectMode::Flat).expect("passes").uses_time);
        let passed = "fn wave(x: f32, t: f32) -> f32 { return sin(x + t); }\nfn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(wave(uv.x, t)); }";
        assert!(program(passed, EffectMode::Flat).expect("passes").uses_time);
        assert!(program(RINGS, EffectMode::Flat).expect("passes").uses_time);
    }

    #[test]
    fn an_image_is_cut_into_tiles_that_cover_it_once() {
        let size = [600u32, 260];
        let side = tile_side(256 * 256);
        assert_eq!(side, 256);
        let n = tile_count(size, side);
        assert_eq!(n, 3 * 2);
        let mut covered = 0u64;
        for i in 0..n {
            let [x, y, w, h] = tile_at(size, side, i).expect("a tile");
            assert!(w > 0 && h > 0 && x + w <= size[0] && y + h <= size[1]);
            covered += u64::from(w) * u64::from(h);
        }
        assert_eq!(covered, 600 * 260, "every pixel once");
        assert!(tile_at(size, side, n).is_none());
        assert_eq!(tile_at(size, side, 5), Some([400, 130, 200, 130]));
        for w in [1u32, 2, 3, 7, 255, 256, 257, 480, 601, 1023] {
            for h in [1u32, 5, 130, 270, 513] {
                for side in [1u32, 2, 3, 16, 31, 243, 256] {
                    let n = tile_count([w, h], side);
                    let mut px = 0u64;
                    for i in 0..n {
                        let [x, y, tw, th] = tile_at([w, h], side, i)
                            .unwrap_or_else(|| panic!("tile {i} of {n} of {w}×{h} by {side}"));
                        assert!(tw <= side && th <= side && x + tw <= w && y + th <= h);
                        px += u64::from(tw) * u64::from(th);
                    }
                    assert_eq!(px, u64::from(w) * u64::from(h), "{w}×{h} by {side}");
                    assert!(tile_at([w, h], side, n).is_none());
                }
            }
        }
        assert_eq!(tile_side(1000), 31);
        assert_eq!(tile_side(0), 1);
        assert_eq!(tile_count([0, 10], 16), 0);
        assert!(tile_at([0, 10], 16, 0).is_none());
    }
}
