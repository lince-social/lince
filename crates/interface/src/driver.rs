//! The driver: the program driven by the names of its controls, for the cases the Laboratory
//! runs (`05am`).
//!
//! A **case** is a text file ([`case`]): what its Cell holds, then steps — press, type, choose,
//! wait for a state, expect one. `lince-interface drive` ([`suite`]) runs cases, each in a process of
//! its own on a temporary data directory and Cell made for it, never the user's, and reports
//! what each step did and the first that failed with its file, line and reason.
//!
//! Inside the window run a case is carried out by [`run`]: controls are found on the Content
//! thread by their accessible role and name ([`find`]), the Stage thread says where each is on
//! the output (`Adder::locate`), and input goes on the Stage's control lane ([`input`]), so a
//! click is routed by the Stage's own hit test.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`case`] | The case file's form and its parser |
//! | [`find`] | Controls by role and name, on the Content thread; the accessible tree as text |
//! | [`input`] | Keys and chords as the Stage's key path takes them |
//! | [`run`] | The steps carried out; waits, expectations, the paint check, pictures, stress |
//! | [`provider`] | `provider scripted`: a case's own model provider on 127.0.0.1, two models and scripted replies |
//! | [`requirements`] | The requirements of `Lince.lingua` tied to their cases |
//! | [`suite`] | `lince-interface drive`: the selection, a process and a directory per case, the report |
//! | [`laboratory`] | "open-laboratory": the panel opened from the running program; a report in one line |
//! | [`panel`] | The Laboratory's panel, the store's "Laboratory": selections, Stop, Stress, Export, progress and results |
//! | [`resources`] | What each element holds, sorted and paged, with its start-up issues |
//! | [`showoff`] | The Showoff workspace inside the running program |
//! | [`clay`] | The Laboratory shelf's Block of clay: a sparse field of bricks carved, walked and checked |
//! | [`stone`] | The Laboratory's Resting stone: a collision proxy replaced under a sleeping stone at a step boundary (stage 032) |
//! | [`cave`] | The Laboratory's Cave overhang: a cave walked under its overhang and through a protected passage, edited, reopened and simplified (stage 033) |
//! | [`bench_castle`] | A Laboratory Castle over a bench on the one store: fields, buttons and status lines, its store in the data directory |
//! | [`joint`] | The Laboratory's Constrained joint: two parts around a joint posed to its limit, reopened, and refused relations named (stage 034) |
//! | [`finish`] | The Laboratory's Exact finish: a jointed part's fillet edited and reopened, a failed finish named, 200 parts checked by intervals (stage 062) |
//! | [`articulated`] | The Laboratory's Articulated pose: a character's arm and a crane posed forward or by their end effectors, refused and undone (stage 037) |
//! | [`structure`] | The Laboratory's Structure: walls, a slab and openings from shared definitions, a door moved in plan and section, reopened (stage 064) |
//! | [`rigid`] | The Laboratory's Jointed body: a rigid arm on a limited joint run, paused, stepped, reset and replayed in a bounded Dynamics world (stage 126) |
//! | [`workers`] | The Laboratory's "Workers": two of B53's jobs as bounded workers (stage 058a) |
//! | [`events`] | The events bench: the time and event kernel's trace strip and the loop it refuses |
//! | [`garden`] | The Laboratory shelf's Cell garden: a cellular automaton run, paused, stepped and reset |
//! | [`rig`] | The Laboratory shelf's Rigged arm: weights, a corrective, an attachment and the bind's repair after a topology change (stage 038) |
//! | [`motion`] | The Laboratory shelf's Movement clip: two occurrences walking from idle at different times, a joint curve, rates by distance, retargets (stage 039) |
//! | [`study`] | The Laboratory shelf's Protein study: a specimen as its own root, normal modes against its B-factors in a bounded worker (stage 135) |
//! | [`parts`] | The Laboratory's parts catalogue: a typed search, a part placed and its closure reopened offline |
//! | [`scope`] | The scope bench: an ideal probe, a meter and a triggered capture on the native network solver |
//! | [`part_update`] | The Laboratory's library part update: a part pinned, forked and refreshed three-way, accepted and undone |
//! | [`editable_import`] | The Laboratory's editable import: a supplied model imported in a bounded worker, placed twice, one copy edited, reopened and inspected apart (stage 076) |
//! | [`experiment`] | The circuit experiment: an RC's resistor swept against assertions, one value adopted, the experiment reopened and reproduced |
//! | [`fault`] | The fault bench: wiring, model, solver and rating faults told apart, a fuse's dwell, pause, reset, power cycle and restart |
//! | [`anatomy_reference`] | The Laboratory's anatomical reference: a named structure of a pack generated in code found in two views of the rigged arm, annotated, hidden, reopened and recovered (stage 040) |
//! | [`character_detail`] | The Laboratory's character detail: a low-detail walker while its anatomy is inspected, the detailed view closed and its release measured, pose and annotation recovered (stage 042) |
//! | [`furnish_room`] | The Laboratory's furnished room: Fiote furnishes a bounded room through the native command path, a request is cancelled, the operator moves a piece by hand and the room reopens (stage 041) |
//! | [`scene_candidate`] | The Laboratory's generated scene: a Fiote worker's recipe validated, repaired, laid out around a kept landmark, previewed, adopted and edited by hand (stage 092) |
//! | [`observed_layer`] | The Laboratory's observed layer: Model once over a camera window, an old calibration generation rejected, the layer adopted and reopened with its attribution and no frames (stage 097) |
//! | [`mounted_panel`] | The Laboratory's mounted panel: a Sand mounted on a wall typed into, its focus given back to the canvas, resized, carried by the turned wall, reopened, unmounted and mounted again with one content identity (stage 025) |
//! | [`possess`] | Possession for placement: one of two copies of a shared definition moved and turned as it, cancelled, committed, undone and reopened (stage 047) |
//! | [`delay`] | The delay preview: a shipment delayed in an isolated operational scenario, its consequences, and the accepted ledger after discarding it (stage 105) |
//! | [`camera_feeds`] | The Laboratory's camera feeds: two providers attached to a room, a 1080p feed on shared surfaces, the frustum following the room, format change, stall, revocation and a save with no frame (stage 094) |
//! | [`frame_inspection`] | The Laboratory's frame inspection: Fiote and the native control inspect the doorway camera through one expiring frame reference, compared with the fixture; a revoked request refused and its frame released (stage 095) |
//! | [`scenario_scene`] | "Show in scene": a scenario's parts ghosted on their delivery dates beside the accepted scene, one kept, the rest discarded (stage 105a) |
//! | [`tour`] | The observation tour: opt in, interrupt a scale transition, resume only on request, return and release demand (stage 111) |
//! | [`ailuros_project`] | The Ailuros Project Castle: one portable `.ailuros` engineering project created, opened, checked, run and saved through the installed controls (Ailuros Authoring) |
//! | [`character_walk`] | The Laboratory's character walk: the supplied character walked through a room by its owner while another participant observes through presence; camera, owner and presence apart (stage 035) |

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
pub mod run;
pub mod scale_entry;
pub mod scenario_scene;
pub mod scene_candidate;
pub(crate) mod science_study;
pub mod scope;
pub(crate) mod sensor_lamp;
pub mod sheet_pattern;
pub mod shop_drawing;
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

/// What a driven window run is given (`WindowOptions::drive`).
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub case: case::Case,
    /// The headless GPU host, which reads its picture back, instead of the null host.
    pub picture: bool,
    /// Where pictures and crops are written.
    pub out_dir: std::path::PathBuf,
    /// Where each failure is written as it happens ([`run::Reach::journal`]).
    pub journal: Option<std::path::PathBuf>,
    /// The case's time limit from its first step ([`run::Reach::limit`]).
    pub limit: Option<std::time::Duration>,
}

/// Threads of the program doing work a case may be waiting for (a bench that runs in real time
/// on a thread of its own, its status unchanged until it ends): while any runs, the drive's
/// no-progress rule counts the program as busy rather than still.
static BACKGROUND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One such piece of work, counted from [`Working::start`] until it is dropped.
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

/// Whether a [`Working`] is under way.
pub(crate) fn background_work() -> bool {
    BACKGROUND.load(std::sync::atomic::Ordering::Relaxed) > 0
}
