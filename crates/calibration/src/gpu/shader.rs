//! WGSL → SPIR-V through naga, the translator the design names for its shaders.

use naga::valid::{Capabilities, ValidationFlags, Validator};

pub struct Compiled {
    pub module: naga::Module,
    pub info: naga::valid::ModuleInfo,
}

/// Parse and validate a WGSL module. Panics with naga's annotated diagnostic on error: every shader in this
/// program is either written here or generated here, so a failure is a bug in this crate.
pub fn parse(label: &str, source: &str) -> Compiled {
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(m) => m,
        Err(e) => panic!("WGSL parse error in {label}:\n{}", e.emit_to_string(source)),
    };
    let info = match Validator::new(ValidationFlags::all(), Capabilities::all()).validate(&module) {
        Ok(i) => i,
        Err(e) => panic!("WGSL validation error in {label}:\n{}", e.emit_to_string(source)),
    };
    Compiled { module, info }
}

/// SPIR-V for one entry point. No coordinate adjustment (clip space is produced Vulkan-native by the shaders),
/// no injected loop bound and no index clamping: engine shaders are trusted code.
pub fn spirv(label: &str, c: &Compiled, stage: naga::ShaderStage, entry: &str) -> Vec<u32> {
    let mut options = naga::back::spv::Options::default();
    options.lang_version = (1, 3);
    options.flags = naga::back::spv::WriterFlags::empty();
    options.force_loop_bounding = false;
    options.emit_int_div_checks = false;
    let pipeline = naga::back::spv::PipelineOptions { shader_stage: stage, entry_point: entry.to_string() };
    match naga::back::spv::write_vec(&c.module, &c.info, &options, Some(&pipeline)) {
        Ok(words) => words,
        Err(e) => panic!("SPIR-V generation failed for {label}/{entry}: {e:?}"),
    }
}

/// The cost measure of the design's user-shader check (`04c` C8): the number of expressions of a function plus,
/// for every call site, the count of the callee. The call graph of WGSL is acyclic, so recursion terminates.
pub fn expression_bound(module: &naga::Module, function: naga::Handle<naga::Function>) -> u64 {
    fn walk_block(module: &naga::Module, block: &naga::Block, total: &mut u64) {
        for stmt in block.iter() {
            match stmt {
                naga::Statement::Call { function, .. } => *total += expression_bound(module, *function),
                naga::Statement::Block(b) => walk_block(module, b, total),
                naga::Statement::If { accept, reject, .. } => {
                    // The two arms of a branch count as the larger one.
                    let mut a = 0;
                    let mut r = 0;
                    walk_block(module, accept, &mut a);
                    walk_block(module, reject, &mut r);
                    *total += a.max(r);
                }
                naga::Statement::Switch { cases, .. } => {
                    let mut worst = 0;
                    for case in cases {
                        let mut c = 0;
                        walk_block(module, &case.body, &mut c);
                        worst = worst.max(c);
                    }
                    *total += worst;
                }
                naga::Statement::Loop { body, continuing, .. } => {
                    // Not reachable for accepted user programs (loops are refused); counted once for engine code.
                    walk_block(module, body, total);
                    walk_block(module, continuing, total);
                }
                _ => {}
            }
        }
    }
    let f = &module.functions[function];
    let mut total = f.expressions.len() as u64;
    walk_block(module, &f.body, &mut total);
    total
}

/// Expression statistics of a function, for the report: how many of the expressions do arithmetic.
#[derive(Default, Debug, Clone)]
pub struct ExprStats {
    pub total: u64,
    pub binary: u64,
    pub unary: u64,
    pub math: u64,
    pub select: u64,
    pub compose_or_splat: u64,
    pub swizzle_or_access: u64,
    pub load: u64,
    pub literal_or_constant: u64,
    pub other: u64,
}

pub fn expr_stats(f: &naga::Function) -> ExprStats {
    let mut s = ExprStats::default();
    for (_, e) in f.expressions.iter() {
        s.total += 1;
        use naga::Expression as E;
        match e {
            E::Binary { .. } => s.binary += 1,
            E::Unary { .. } => s.unary += 1,
            E::Math { .. } | E::Relational { .. } | E::Derivative { .. } => s.math += 1,
            E::Select { .. } => s.select += 1,
            E::Compose { .. } | E::Splat { .. } | E::As { .. } => s.compose_or_splat += 1,
            E::Swizzle { .. } | E::Access { .. } | E::AccessIndex { .. } => s.swizzle_or_access += 1,
            E::Load { .. } => s.load += 1,
            E::Literal(_) | E::Constant(_) | E::ZeroValue(_) | E::Override(_) => s.literal_or_constant += 1,
            _ => s.other += 1,
        }
    }
    s
}

pub fn find_function(module: &naga::Module, name: &str) -> Option<naga::Handle<naga::Function>> {
    module.functions.iter().find(|(_, f)| f.name.as_deref() == Some(name)).map(|(h, _)| h)
}
