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
//! | [`requirements`] | The requirements of `Lince.lingua` tied to their cases |
//! | [`suite`] | `lince-interface drive`: the selection, a process and a directory per case, the report |
//! | [`laboratory`] | "open-laboratory": the panel opened from the running program; a report in one line |
//! | [`panel`] | The Laboratory's panel, the store's "Laboratory": selections, Stop, Stress, Export, progress and results |
//! | [`resources`] | What each element holds, sorted and paged, with its start-up issues |
//! | [`showoff`] | The Showoff workspace inside the running program |
//! | [`clay`] | The Laboratory shelf's Block of clay: a sparse field of bricks carved, walked and checked |
//! | [`stone`] | The Laboratory's Resting stone: a collision proxy replaced under a sleeping stone at a step boundary (stage 032) |
//! | [`workers`] | The Laboratory's "Workers": two of B53's jobs as bounded workers (stage 058a) |
//! | [`events`] | The events bench: the time and event kernel's trace strip and the loop it refuses |
//! | [`garden`] | The Laboratory shelf's Cell garden: a cellular automaton run, paused, stepped and reset |
//! | [`study`] | The Laboratory shelf's Protein study: a specimen as its own root, normal modes against its B-factors in a bounded worker (stage 135) |
//! | [`parts`] | The Laboratory's parts catalogue: a typed search, a part placed and its closure reopened offline |
//! | [`scope`] | The scope bench: an ideal probe, a meter and a triggered capture on the native network solver |
//! | [`part_update`] | The Laboratory's library part update: a part pinned, forked and refreshed three-way, accepted and undone |
//! | [`experiment`] | The circuit experiment: an RC's resistor swept against assertions, one value adopted, the experiment reopened and reproduced |
//! | [`fault`] | The fault bench: wiring, model, solver and rating faults told apart, a fuse's dwell, pause, reset, power cycle and restart |
//! | [`delay`] | The delay preview: a shipment delayed in an isolated operational scenario, its consequences, and the accepted ledger after discarding it (stage 105) |
//! | [`camera_feeds`] | The Laboratory's camera feeds: two providers attached to a room, a 1080p feed on shared surfaces, the frustum following the room, format change, stall, revocation and a save with no frame (stage 094) |
//! | [`furnish_room`] | The Laboratory's furnished room: Fiote furnishes a bounded room through the native command path, a request is cancelled, the operator moves a piece by hand and the room reopens (stage 041) |
//! | [`scene_candidate`] | The Laboratory's generated scene: a Fiote worker's recipe validated, repaired, laid out around a kept landmark, previewed, adopted and edited by hand (stage 092) |

mod behavior_detail;
pub mod camera_feeds;
pub mod case;
pub mod clay;
pub mod corridor;
pub mod crystal_cell;
pub mod crystal_tensor;
pub mod delay;
pub mod domains;
pub mod events;
pub mod experiment;
pub mod fault;
pub mod find;
pub mod furnish_room;
pub mod garden;
pub mod heat_history;
pub mod input;
pub mod kamalie;
pub mod laboratory;
pub mod laminate;
mod lamp_trace;
pub mod panel;
pub mod part_update;
pub mod parts;
pub mod requirements;
pub mod resources;
pub mod run;
pub mod scene_candidate;
pub mod scope;
pub mod shop_drawing;
pub mod showoff;
pub mod specimen_root;
pub mod steady_heat;
pub mod stone;
pub mod study;
mod study_observer;
pub mod suite;
pub mod thermal_fidelity;
pub mod workers;

/// What a driven window run is given (`WindowOptions::drive`).
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub case: case::Case,
    /// The headless GPU host, which reads its picture back, instead of the null host.
    pub picture: bool,
    /// Where pictures and crops are written.
    pub out_dir: std::path::PathBuf,
}
