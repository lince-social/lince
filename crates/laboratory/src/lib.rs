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

pub mod avr_gpio;
pub mod bounded;
pub mod bracket;
pub mod coax_field;
pub mod decay_inventory;
pub mod eigen;
pub mod enm;
pub mod film_growth;
pub mod geist;
pub mod heat_response;
pub mod led_curve;
pub mod orbit;
pub mod planet_position;
pub mod report;
pub mod specimen;
pub mod study;
pub mod study_input;
pub mod thermistor;
pub mod trace_resistance;
pub mod water_photons;

/// The bundled specimen: an authored 36-residue helix-loop-helix whose B-factors are authored by
/// a stated rule, not measured (the file says so). A real deposited entry is opened by path.
pub const FIXTURE: &str = include_str!("../data/hairpin.mmcif");
/// The bundled specimen's name.
pub const FIXTURE_NAME: &str = "hairpin.mmcif";

pub mod cohesive_opening;
pub mod conformation_score;
pub mod esp32s3;
pub mod firmware_mcu;
pub mod glb;
pub mod hydrogen_orbital;
pub mod lj_minimum;
pub mod lj_motion;
/// The methods a program registers for its workers (`lince_worker::child::main_with`).
pub mod material_import;
pub mod opamp;
pub mod opamp_dc;
pub mod oxygen_equilibrium;
pub mod phase_exchange;
pub mod reaction_crossing;
pub mod relaxation_cycle;
pub mod robertson;
pub mod scalar_study;
pub mod specialist;
pub mod spruce_growth;
pub mod synthetic_viscoelastic;

pub mod acoustic_duct;
pub mod coupon_press;
pub mod laminar_channel;
pub mod soil_settlement;
pub mod thermal_expansion;
pub mod thermoelastic_step;

pub mod forward_hinge;
pub mod isometric_force;
pub mod strand_vibration;
pub mod tissue_relaxation;

pub mod elasticity;

pub const METHODS: &[lince_worker::Method] = &[
    geist::worker::METHOD,
    geist::engineering::document::METHOD,
    geist::control::worker::METHOD,
    geist::site::project::METHOD,
    lj_minimum::PROFILE.worker,
    lj_motion::PROFILE.worker,
    hydrogen_orbital::PROFILE.worker,
    reaction_crossing::PROFILE.worker,
    conformation_score::PROFILE.worker,
    lince_worker::Method {
        name: thermistor::METHOD,
        run: thermistor::run,
    },
    lince_worker::Method {
        name: trace_resistance::METHOD,
        run: trace_resistance::run,
    },
    lince_worker::Method {
        name: coax_field::SECTION,
        run: coax_field::section,
    },
    lince_worker::Method {
        name: coax_field::METHOD,
        run: coax_field::run,
    },
    lince_worker::Method {
        name: led_curve::METHOD,
        run: led_curve::run,
    },
    lince_worker::Method {
        name: film_growth::SECTION,
        run: film_growth::section,
    },
    lince_worker::Method {
        name: film_growth::METHOD,
        run: film_growth::run,
    },
    oxygen_equilibrium::PROFILE.worker,
    robertson::PROFILE.worker,
    phase_exchange::PROFILE.worker,
    spruce_growth::PROFILE.worker,
    lince_worker::Method {
        name: water_photons::METHOD,
        run: water_photons::run,
    },
    lince_worker::Method {
        name: decay_inventory::METHOD,
        run: decay_inventory::run,
    },
    lince_worker::Method {
        name: heat_response::METHOD,
        run: heat_response::run,
    },
    lince_worker::Method {
        name: planet_position::METHOD,
        run: planet_position::run,
    },
    lince_worker::Method {
        name: orbit::METHOD,
        run: orbit::run,
    },
    lince_worker::Method {
        name: avr_gpio::METHOD,
        run: avr_gpio::run,
    },
    lince_worker::Method {
        name: <relaxation_cycle::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<relaxation_cycle::Method>,
    },
    lince_worker::Method {
        name: <cohesive_opening::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<cohesive_opening::Method>,
    },
    lince_worker::Method {
        name: <coupon_press::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<coupon_press::Method>,
    },
    lince_worker::Method {
        name: <soil_settlement::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<soil_settlement::Method>,
    },
    lince_worker::Method {
        name: <thermal_expansion::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<thermal_expansion::Method>,
    },
    lince_worker::Method {
        name: <thermoelastic_step::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<thermoelastic_step::Method>,
    },
    lince_worker::Method {
        name: <laminar_channel::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<laminar_channel::Method>,
    },
    lince_worker::Method {
        name: <acoustic_duct::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<acoustic_duct::Method>,
    },
    lince_worker::Method {
        name: <strand_vibration::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<strand_vibration::Method>,
    },
    lince_worker::Method {
        name: <forward_hinge::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<forward_hinge::Method>,
    },
    lince_worker::Method {
        name: <isometric_force::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<isometric_force::Method>,
    },
    lince_worker::Method {
        name: <tissue_relaxation::Method as scalar_study::Study>::METHOD,
        run: scalar_study::evaluate::<tissue_relaxation::Method>,
    },
    lince_worker::Method {
        name: firmware_mcu::METHOD,
        run: firmware_mcu::run,
    },
    lince_worker::Method {
        name: firmware_mcu::BOARD,
        run: firmware_mcu::board,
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
        name: bracket::history::METHOD,
        run: bracket::history::method,
    },
    lince_worker::Method {
        name: bracket::history::PART_METHOD,
        run: bracket::history::part_method,
    },
    lince_worker::Method {
        name: bracket::exchange::METHOD,
        run: bracket::exchange::method,
    },
    lince_worker::Method {
        name: opamp::METHOD,
        run: opamp::method,
    },
    lince_worker::Method {
        name: opamp_dc::METHOD,
        run: opamp_dc::method,
    },
    lince_worker::Method {
        name: glb::METHOD,
        run: glb::method,
    },
];
