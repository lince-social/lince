use crate::bracket::solids as evaluator;
use lince_worker::Method;

#[cfg(feature = "cad-comparison")]
pub(super) mod comparison;
mod exchange;
mod hollow;
mod solids;

pub const METHODS: &[Method] = &[
    Method {
        name: evaluator::METHOD,
        run: |program, parameters| {
            one_core()?;
            evaluator::solids_method(&mut solids::Brepkit::default(), program, parameters)
        },
    },
    Method {
        name: evaluator::IMPORT_METHOD,
        run: |step, request| {
            one_core()?;
            evaluator::import_method(&mut solids::Brepkit::default(), step, request)
        },
    },
    Method {
        name: evaluator::EXPORT_METHOD,
        run: |request, parameters| {
            one_core()?;
            evaluator::export_method(&mut solids::Brepkit::default(), request, parameters)
        },
    },
];

fn one_core() -> Result<(), String> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .use_current_thread()
        .build_global()
        .map_err(|e| e.to_string())
}
