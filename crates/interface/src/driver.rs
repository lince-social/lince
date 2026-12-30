pub(crate) mod acoustic_duct;
pub(crate) mod action_binding;
pub mod ailuros_project;
mod archive;
pub mod anatomy_reference;
pub mod articulated;
mod behavior_detail;
pub(crate) mod spatial_sample;
pub mod bench_castle;
pub mod bound_hatch;
pub mod bracket_editor;
pub mod building_exchange;
pub mod camera_feeds;
pub mod case;
pub mod cave;
pub mod character_detail;
pub mod character_walk;
pub mod circuit_heat;
pub mod city_region;
pub mod clay;
pub mod coax_field;
pub(crate) mod cohesive_opening;
pub(crate) mod compare_behaviors;
pub mod corridor;
mod cost;
mod trials;
pub mod verification;
pub(crate) mod coupon_press;
pub mod crystal_cell;
pub mod crystal_tensor;
pub mod decay_inventory;
pub mod delay;
pub mod domains;
pub mod doorway_bake;
pub mod editable_import;
pub mod events;
pub mod experiment;
pub mod face_references;
pub mod fault;
pub mod fidelity_handoff;
pub mod film_growth;
pub(crate) mod filter_bench;
pub mod find;
pub mod finish;
pub(crate) mod firmware_mcu;
pub(crate) mod forward_hinge;
pub mod frame_inspection;
pub mod furnish_room;
pub mod garden;
pub mod garment;
pub(crate) mod geist;
pub mod heat_history;
pub mod heat_response;
pub mod input;
pub mod inventory_ledger;
pub(crate) mod isometric_force;
pub mod joint;
pub mod joint_loads;
pub mod kamalie;
pub mod laboratory;
pub(crate) mod laminar_channel;
pub mod laminate;
mod lamp_trace;
pub mod led_curve;
mod linked_study;
pub mod model_copies;
pub mod molecule;
pub mod motion;
pub(crate) mod motor_bench;
pub mod mounted_panel;
pub mod named_nets;
pub(crate) mod object_hatch;
pub mod object_trial;
pub mod observed_captures;
pub mod observed_layer;
pub mod orbit;
pub mod panel;
pub mod part_update;
pub mod parts;
pub mod place_packages;
pub mod planet_position;
pub mod possess;
pub mod provider;
pub mod recompute;
pub(crate) mod relaxation_cycle;
pub mod requirements;
pub mod resources;
pub mod rig;
pub mod rigid;
pub mod mechanism;
pub mod run;
pub mod scale_entry;
pub mod scenario_scene;
pub mod scene_candidate;
pub(crate) mod science_study;
pub mod scope;
pub(crate) mod sensor_lamp;
pub mod sheet_pattern;
pub mod shop_drawing;
pub(crate) mod practice;
pub mod showoff;
pub mod small_circuit;
pub(crate) mod soil_settlement;
pub(crate) mod specialist_study;
pub mod specimen_root;
pub mod steady_heat;
pub mod stone;
pub(crate) mod strand_vibration;
pub mod structure;
pub mod study;
mod study_allowance;
mod study_observer;
pub mod suite;
pub mod sun_water;
pub(crate) mod thermal_expansion;
pub mod thermal_fidelity;
pub mod thermistor;
pub(crate) mod thermoelastic_step;
pub(crate) mod tissue_relaxation;
pub mod tour;
pub mod trace_resistance;
pub mod trail_effect;
pub mod water_photons;
pub mod workers;
pub mod workflow_record;

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub case: case::Case,
    pub picture: bool,
    pub out_dir: std::path::PathBuf,
    pub journal: Option<std::path::PathBuf>,
    pub limit: Option<std::time::Duration>,
}

static BACKGROUND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[derive(Debug)]
pub(crate) struct Working(());

impl Working {
    pub(crate) fn start() -> Working {
        BACKGROUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Working(())
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        BACKGROUND.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn background_work() -> bool {
    BACKGROUND.load(std::sync::atomic::Ordering::Relaxed) > 0
}
