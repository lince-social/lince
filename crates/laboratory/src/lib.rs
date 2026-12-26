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
pub mod mechanism;
pub mod orbit;
pub mod planet_position;
pub mod report;
pub mod specimen;
pub mod study;
pub mod study_input;
pub mod thermistor;
pub mod trace_resistance;
pub mod water_photons;

pub const FIXTURE: &str = include_str!("../data/hairpin.mmcif");
pub const FIXTURE_NAME: &str = "hairpin.mmcif";

pub mod cohesive_opening;
pub mod conformation_score;
pub mod esp32s3;
pub mod firmware_mcu;
pub mod glb;
pub mod hydrogen_orbital;
pub mod lj_minimum;
pub mod lj_motion;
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
