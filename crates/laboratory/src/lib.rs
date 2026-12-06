//! Laboratory studies of a standalone specimen (Workspace stage 135; contract 17, D17.4 and
//! D17.6): a protein opened as a root of its own from a bounded PDBx/mmCIF file, and a bounded
//! protocol run on it in a worker, with conditions, results, a plot and an export.
//!
//! | Module | What it does |
//! | --- | --- |
//! | [`specimen`] | The specimen: alpha carbons, B-factors and the source's identity, through stage 049's reader |
//! | [`eigen`] | All eigenpairs of a dense symmetric matrix (Householder, then implicit QL) |
//! | [`enm`] | The anisotropic elastic network: Hessian, normal modes, predicted fluctuations, correlation |
//! | [`study`] | The protocol: a measurement against a known reference, control and condition runs, replicas, comparison; the worker method |
//! | [`report`] | Lines, a CSV table and the B-factor profile plot |
//! | [`bounded`] | A study in a bounded worker, its limits sized to the specimen, its answer adopted by hash |
//!
//! The study claims harmonic fluctuations about the deposited conformation, compared with the
//! file's B-factors; it infers no folding and no molecular dynamics.

pub mod bounded;
pub mod bracket;
pub mod eigen;
pub mod enm;
pub mod report;
pub mod specimen;
pub mod study;

/// The bundled specimen: an authored 36-residue helix-loop-helix whose B-factors are authored by
/// a stated rule, not measured (the file says so). A real deposited entry is opened by path.
pub const FIXTURE: &str = include_str!("../data/hairpin.mmcif");
/// The bundled specimen's name.
pub const FIXTURE_NAME: &str = "hairpin.mmcif";

pub mod firmware_mcu;
/// The methods a program registers for its workers (`lince_worker::child::main_with`).
pub mod material_import;
pub mod opamp;

pub mod elasticity;

pub const METHODS: &[lince_worker::Method] = &[
    lince_worker::Method {
        name: firmware_mcu::METHOD,
        run: firmware_mcu::run,
    },
    lince_worker::Method {
        name: elasticity::METHOD,
        run: elasticity::run,
    },
    lince_worker::Method {
        name: study::METHOD,
        run: study::method,
    },
    lince_worker::Method {
        name: material_import::METHOD,
        run: material_import::run,
    },
    lince_worker::Method {
        name: bracket::METHOD,
        run: bracket::method,
    },
    lince_worker::Method {
        name: bracket::exchange::METHOD,
        run: bracket::exchange::method,
    },
    lince_worker::Method {
        name: opamp::METHOD,
        run: opamp::method,
    },
];
