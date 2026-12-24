//! What the user adds at runtime and how Content learns of it (P-36): the store's catalogue
//! (EM69–EM70), each kind with its default size — a composition 1,000 × 900 (CC11) — and
//! `Op::AddItem` adding one at the centre of the view; the Organ library's Add (a composition
//! from a saved component); and the declaration of any added or restored placement: its builder
//! from its kind and settings (a native component, a default element, a Protein Area, a code editor on
//! a granted file).
//!
//! The Program's components live in Content's World as an extension ([`Placing`]), so code that has
//! only the World (a request's `done`, run through Content's poster) declares with them.

use std::rc::Rc;
use std::sync::Arc;

use lince_components::composition::{self, CompositionDef};
use lince_components::editor;
use lince_components::organ::{OrganDef, OrganOp};
use lince_components::{Components, Kind};
use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Content, Pid, Scene, SceneOp, Text, Value};
use lince_workspace::Workspace;
use lince_workspace::model::{PlacedItem, StoreGroup, StoreKind};
use std::collections::BTreeSet;

use crate::adding::{self, Adder, NewItem, Request};

/// The setting that holds a composition's document.
pub const COMPOSITION_BODY: &str = "composition.body";
/// The setting that names a code editor's file: a source the Backend reads through a grant
/// (`files/<path>` inside Lince's files for now; a picked file's handle later, `05u` #40).
pub const EDITOR_SOURCE: &str = "editor.source";
/// The code editor's text size.
const EDITOR_SIZE: f32 = 14.0;

/// A kind the store offers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    /// The saved scene's native kind (`Content::Native`), given back in `Op::AddItem`.
    pub kind: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Logical px.
    pub size: [f32; 2],
    pub group: StoreGroup,
}

/// The kinds the Program builds and adds from the store, in the old store's order (`edit_mode::
/// builtin_store_entries` at `51684cbe`): the Sands as `SandKind::ALL` listed them (without Sync
/// and Hand Camera, which the old store showed among the Castles), then the Castles in the old
/// store's groups, then what the old store did not have. Each entry is listed in the section the
/// old store showed it in. Sizes: a composition 1,000 × 900 (CC11); panel kinds 520 × 540 (EM70);
/// the boards' as their store entries had them (C72, A45, O1; P-69); the Todo as the product's
/// store had it (a panel kind) and the Kanban board as the design draws it (`05e` §12:
/// 4,760 × 720, seven columns; P-75).
pub const KINDS: &[Entry] = &[
    crate::sands::ENTRIES[0],
    crate::sands::ENTRIES[1],
    crate::sands::ENTRIES[2],
    Entry {
        kind: crate::files::OPERATION,
        name: "Operation",
        description: "Set a Record's quantity to zero by its @slug, or run a /command.",
        size: lince_files::operation::SIZE,
        group: StoreGroup::Sands,
    },
    crate::sands::ENTRIES[5],
    Entry {
        kind: crate::life::TIME_CASTLE,
        name: "Time Castle",
        description: "A quiet clock for upcoming work. Unfold the timeline or open its scheduling and stopwatch controls.",
        size: [420.0, 420.0],
        group: StoreGroup::Sands,
    },
    Entry {
        group: StoreGroup::Sands,
        ..crate::sync::ACCESS
    },
    crate::spaces::components::ENTRY,
    Entry {
        kind: crate::trust::CASTLE,
        name: "Trust",
        description: "Signed contacts, permitted evidence paths and independent checks of claims.",
        size: lince_trust::SIZE,
        group: StoreGroup::Sands,
    },
    Entry {
        group: StoreGroup::Sands,
        ..crate::media::VIDEO_ENTRY
    },
    crate::terminal::ENTRY,
    crate::spaces::components::CELL_ENTRY,
    Entry {
        kind: "organ",
        name: "Organ",
        description: "The components you saved, to inspect and add",
        size: [520.0, 540.0],
        group: StoreGroup::Sands,
    },
    Entry {
        kind: "todo",
        name: "Todo",
        description: "A live task queue with completion, undo, and saved Proteins.",
        size: [520.0, 540.0],
        group: StoreGroup::Sands,
    },
    Entry {
        kind: crate::boards::ONTOLOGY,
        name: "Ontology",
        description: "Manage Linguas, concepts, hierarchy and Record assertions.",
        size: [520.0, 540.0],
        group: StoreGroup::Sands,
    },
    crate::sands::ENTRIES[3],
    crate::sands::ENTRIES[4],
    crate::spaces::components::FREEDOOM_ENTRY,
    crate::media::PREVIEW_ENTRY,
    Entry {
        group: StoreGroup::Castles,
        ..crate::spaces::components::DRAWING_ENTRY
    },
    Entry {
        kind: crate::records::EXTENSIONS,
        name: "Extension Editor",
        description: "Schemas, fields and state labels",
        size: [660.0, 640.0],
        group: StoreGroup::Castles,
    },
    Entry {
        kind: crate::records::DROPDOWN,
        name: "Dropdown Sand",
        description: "Single or multiple choices",
        size: [660.0, 640.0],
        group: StoreGroup::Castles,
    },
    crate::sync::SYNC,
    crate::sync::ORGAN,
    Entry {
        group: StoreGroup::Castles,
        ..crate::media::hand::ENTRY
    },
    Entry {
        kind: crate::instinct::READER,
        name: "Instinct",
        description: "Read Lince's guide and tutorials.",
        size: lince_instinct::SIZE,
        group: StoreGroup::Castles,
    },
    Entry {
        kind: crate::records::PROTEIN,
        name: "Protein Castle",
        description: "Build a query and browse live results.",
        size: lince_records::protein::SIZE,
        group: StoreGroup::Castles,
    },
    Entry {
        kind: crate::life::KARMA,
        name: "Karma Castle",
        description: "Condition, threshold, consequence. Reuse fields and watch live readings.",
        size: [980.0, 620.0],
        group: StoreGroup::Castles,
    },
    Entry {
        kind: crate::life::FREQUENCY,
        name: "Frequency Castle",
        description: "Create, edit, and delete shared frequencies.",
        size: lince_life::frequency::SIZE,
        group: StoreGroup::Castles,
    },
    crate::sync::TRANSFERS,
    Entry {
        kind: crate::files::COMMAND,
        name: "Command Castle",
        description: "A saved shell script: edit it, run it on this machine, and read its recent runs.",
        size: lince_files::command::SIZE,
        group: StoreGroup::Castles,
    },
    crate::fiote::ENTRY,
    Entry {
        kind: crate::records::CASTLE,
        name: "Record Castle",
        description: "Find a Record by its properties, or create one with the values you enter.",
        size: [560.0, 680.0],
        group: StoreGroup::Castles,
    },
    Entry {
        kind: crate::records::RELATION,
        name: "Relation Castle",
        description: "Connected Records pull toward one another, settle around their spawn center and repel overlapping cards.",
        size: crate::records::RELATION_SIZE,
        group: StoreGroup::Castles,
    },
    crate::media::RECORDER_ENTRY,
    Entry {
        kind: crate::files::DOCUMENT,
        name: "Document Viewer Castle",
        description: "Read PDF and EPUB books and keep your place across restarts.",
        size: lince_files::document::SIZE,
        group: StoreGroup::Castles,
    },
    crate::demeter::ENTRY,
    Entry {
        kind: crate::files::EXPLORER,
        name: "File Explorer Castle",
        description: "Browse directories, search paths, and open files in an IDE Castle.",
        size: lince_files::explorer::SIZE,
        group: StoreGroup::Castles,
    },
    Entry {
        kind: crate::ide::KIND,
        name: "IDE Castle",
        description: "Edit files in tabs beside a project's folders, with search and the language tools you installed.",
        size: lince_ide::SIZE,
        group: StoreGroup::Castles,
    },
    crate::spaces::components::SHADER_ENTRY,
    Entry {
        kind: crate::boards::ASSERTIONS,
        name: "Assertion Castle",
        description: "Order Protein records by an assertion quantity, then renumber them from 1.",
        size: [900.0, 680.0],
        group: StoreGroup::Castles,
    },
    Entry {
        kind: crate::boards::CALENDAR,
        name: "Calendar",
        description: "Browse dates and plan Records.",
        size: [840.0, 680.0],
        group: StoreGroup::Castles,
    },
    crate::spaces::components::MAP_ENTRY,
    crate::spaces::components::SIMULATION_ENTRY,
    Entry {
        kind: "kanban",
        name: "Kanban",
        description: "Tasks in seven columns: a card dropped in a column takes its quantity and concept.",
        size: [4_760.0, 720.0],
        group: StoreGroup::Castles,
    },
    COMPOSITION,
    Entry {
        kind: "castles",
        name: "Custom Castles",
        description: "Save the selection under a name, then add it again anywhere",
        size: [520.0, 540.0],
        group: StoreGroup::Castles,
    },
    crate::canvas_host::topology::ENTRY,
    crate::canvas_host::physical::ENTRY,
    crate::sync::LOCATION,
    crate::named_feed_event::ENTRY,
    crate::driver::specimen_root::ENTRY,
    crate::control_picker::ENTRY,
    crate::measured_registration::ENTRY,
    crate::import_review::ENTRY,
    crate::composed_walk::ENTRY,
    crate::curated_revision::ENTRY,
    crate::region_review::ENTRY,
    crate::place_fragment::ENTRY,
    crate::city_revisit::ENTRY,
    crate::terrain_drape::ENTRY,
    crate::generated_review::ENTRY,
    crate::periodic_observation::ENTRY,
    crate::driver::ailuros_project::ENTRY,
    crate::driver::bracket_editor::ENTRY,
    crate::driver::laminate::ENTRY,
    crate::driver::thermistor::ENTRY,
    crate::driver::trace_resistance::ENTRY,
    crate::driver::coax_field::ENTRY,
    crate::driver::led_curve::ENTRY,
    crate::driver::film_growth::ENTRY,
    crate::driver::water_photons::ENTRY,
    crate::driver::decay_inventory::ENTRY,
    crate::driver::heat_response::ENTRY,
    crate::driver::planet_position::ENTRY,
    crate::driver::orbit::ENTRY,
    crate::driver::bound_hatch::ENTRY,
    crate::driver::corridor::ENTRY,
    crate::driver::sheet_pattern::ENTRY,
    crate::driver::steady_heat::ENTRY,
    crate::driver::heat_history::ENTRY,
    crate::driver::thermal_fidelity::ENTRY,
    crate::visitor_copy::ENTRY,
    crate::depth_changes::ENTRY,
    crate::globe_place::ENTRY,
    crate::driver::crystal_cell::ENTRY,
    crate::driver::shop_drawing::ENTRY,
    crate::driver::crystal_tensor::ENTRY,
    crate::lj_minimum::ENTRY,
    crate::lj_motion::ENTRY,
    crate::hydrogen_orbital::ENTRY,
    crate::reaction_crossing::ENTRY,
    crate::conformation_score::ENTRY,
    crate::oxygen_equilibrium::ENTRY,
    crate::robertson::ENTRY,
    crate::phase_exchange::ENTRY,
    crate::spruce_growth::ENTRY,
    crate::mesh_bake::ENTRY,
    crate::compose_local::ENTRY,
    crate::photo_reconstruction::ENTRY,
    crate::driver::panel::ENTRY,
    crate::driver::domains::ENTRY,
    crate::driver::clay::ENTRY,
    crate::driver::stone::ENTRY,
    crate::driver::joint::ENTRY,
    crate::driver::finish::ENTRY,
    crate::driver::articulated::ENTRY,
    crate::driver::structure::ENTRY,
    crate::driver::rigid::ENTRY,
    crate::driver::cave::ENTRY,
    crate::driver::garden::ENTRY,
    crate::driver::relaxation_cycle::ENTRY,
    crate::driver::cohesive_opening::ENTRY,
    crate::driver::coupon_press::ENTRY,
    crate::driver::soil_settlement::ENTRY,
    crate::driver::thermal_expansion::ENTRY,
    crate::driver::thermoelastic_step::ENTRY,
    crate::driver::laminar_channel::ENTRY,
    crate::driver::acoustic_duct::ENTRY,
    crate::driver::strand_vibration::ENTRY,
    crate::driver::forward_hinge::ENTRY,
    crate::driver::isometric_force::ENTRY,
    crate::driver::tissue_relaxation::ENTRY,
    crate::driver::kamalie::ENTRY,
    crate::driver::object_hatch::ENTRY,
    crate::driver::compare_behaviors::ENTRY,
    crate::driver::firmware_mcu::ENTRY,
    crate::driver::motor_bench::ENTRY,
    crate::driver::filter_bench::ENTRY,
    crate::driver::sensor_lamp::ENTRY,
    crate::driver::sensor_lamp::HOUSING,
    crate::driver::action_binding::ENTRY,
    crate::driver::study::ENTRY,
    crate::driver::workflow_record::ENTRY,
    crate::driver::anatomy_reference::local::ENTRY,
    crate::driver::rig::ENTRY,
    crate::driver::motion::ENTRY,
];

/// The composition's store entry: what the Organ library's Add places too.
pub const COMPOSITION: Entry = Entry {
    kind: "composition",
    name: "Composition",
    description: "A component of parts, their settings and event bindings",
    size: [1_000.0, 900.0],
    group: StoreGroup::Castles,
};

/// A component crate wired into the Program (P-69): the saved scene's native kinds it builds, which of
/// them are its default elements — seeded into every workspace once (a new one's with its other
/// defaults, an earlier one's at start; P-31's rule, so a removed one stays removed) and restored
/// through the additions' path like the store's kinds — and how an item of one is declared: its
/// builder from its kind and settings, its view state watched for saving (`saving`). Its store
/// entries go in [`KINDS`], its fields in `fields::FIELDS`; it is installed in Content in
/// `window::run`. A component crate adds one line to [`COMPONENTS`].
pub struct ComponentKinds {
    pub is_kind: fn(&str) -> bool,
    pub is_default: fn(&str) -> bool,
    /// (World, item, kind, title, settings, persistent id, Stage workspace) → declared.
    pub declare: fn(&mut World, ItemId, &str, &str, &[(Text, Value)], Pid, u8) -> bool,
    /// Items removed: what it kept for them goes.
    pub forget: fn(&mut World, &[ItemId]),
    /// The settings a new item of one of its store kinds starts with.
    pub starting: fn(&str) -> Vec<(Text, Value)>,
    /// The workspace setting that says its default elements were seeded.
    pub seeded: &'static str,
    /// A workspace's default elements of this component, with the setting that says so; the
    /// workspace's corner mark, when it has one, can reveal them.
    pub seed_ops: fn(Pid, Option<Pid>) -> Vec<SceneOp>,
}

/// The component crates wired into the Program.
pub const COMPONENTS: &[ComponentKinds] = &[
    crate::named_feed_event::COMPONENTS,
    crate::driver::specimen_root::COMPONENTS,
    crate::control_picker::COMPONENTS,
    crate::measured_registration::COMPONENTS,
    crate::import_review::COMPONENTS,
    crate::composed_walk::COMPONENTS,
    crate::curated_revision::COMPONENTS,
    crate::region_review::COMPONENTS,
    crate::place_fragment::COMPONENTS,
    crate::city_revisit::COMPONENTS,
    crate::terrain_drape::COMPONENTS,
    crate::generated_review::COMPONENTS,
    crate::periodic_observation::COMPONENTS,
    crate::driver::ailuros_project::COMPONENTS,
    crate::driver::bracket_editor::COMPONENTS,
    crate::driver::laminate::COMPONENTS,
    crate::driver::thermistor::COMPONENTS,
    crate::driver::trace_resistance::COMPONENTS,
    crate::driver::coax_field::COMPONENTS,
    crate::driver::led_curve::COMPONENTS,
    crate::driver::film_growth::COMPONENTS,
    crate::driver::water_photons::COMPONENTS,
    crate::driver::decay_inventory::COMPONENTS,
    crate::driver::heat_response::COMPONENTS,
    crate::driver::planet_position::COMPONENTS,
    crate::driver::orbit::COMPONENTS,
    crate::driver::bound_hatch::COMPONENTS,
    crate::driver::corridor::COMPONENTS,
    crate::driver::sheet_pattern::COMPONENTS,
    crate::driver::steady_heat::COMPONENTS,
    crate::driver::heat_history::COMPONENTS,
    crate::driver::thermal_fidelity::COMPONENTS,
    crate::visitor_copy::COMPONENTS,
    crate::depth_changes::COMPONENTS,
    crate::globe_place::COMPONENTS,
    crate::driver::crystal_cell::COMPONENTS,
    crate::driver::shop_drawing::COMPONENTS,
    crate::driver::crystal_tensor::COMPONENTS,
    crate::lj_minimum::COMPONENTS,
    crate::lj_motion::COMPONENTS,
    crate::hydrogen_orbital::COMPONENTS,
    crate::reaction_crossing::COMPONENTS,
    crate::conformation_score::COMPONENTS,
    crate::oxygen_equilibrium::COMPONENTS,
    crate::robertson::COMPONENTS,
    crate::phase_exchange::COMPONENTS,
    crate::spruce_growth::COMPONENTS,
    crate::mesh_bake::COMPONENTS,
    crate::compose_local::COMPONENTS,
    crate::photo_reconstruction::COMPONENTS,
    crate::driver::panel::COMPONENTS,
    crate::driver::clay::COMPONENTS,
    crate::driver::stone::COMPONENTS,
    crate::driver::joint::COMPONENTS,
    crate::driver::finish::COMPONENTS,
    crate::driver::articulated::COMPONENTS,
    crate::driver::structure::COMPONENTS,
    crate::driver::rigid::COMPONENTS,
    crate::driver::cave::COMPONENTS,
    crate::driver::garden::COMPONENTS,
    crate::driver::relaxation_cycle::COMPONENTS,
    crate::driver::cohesive_opening::COMPONENTS,
    crate::driver::coupon_press::COMPONENTS,
    crate::driver::soil_settlement::COMPONENTS,
    crate::driver::thermal_expansion::COMPONENTS,
    crate::driver::thermoelastic_step::COMPONENTS,
    crate::driver::laminar_channel::COMPONENTS,
    crate::driver::acoustic_duct::COMPONENTS,
    crate::driver::strand_vibration::COMPONENTS,
    crate::driver::forward_hinge::COMPONENTS,
    crate::driver::isometric_force::COMPONENTS,
    crate::driver::tissue_relaxation::COMPONENTS,
    crate::driver::kamalie::COMPONENTS,
    crate::driver::object_hatch::COMPONENTS,
    crate::driver::compare_behaviors::COMPONENTS,
    crate::driver::firmware_mcu::COMPONENTS,
    crate::driver::motor_bench::COMPONENTS,
    crate::driver::filter_bench::COMPONENTS,
    crate::driver::sensor_lamp::COMPONENTS,
    crate::driver::action_binding::COMPONENTS,
    crate::driver::study::COMPONENTS,
    crate::driver::workflow_record::COMPONENTS,
    crate::driver::anatomy_reference::local::COMPONENTS,
    crate::driver::rig::COMPONENTS,
    crate::driver::motion::COMPONENTS,
    crate::sync::COMPONENTS,
    crate::sands::COMPONENTS,
    crate::fiote::COMPONENTS,
    crate::media::COMPONENTS,
    crate::spaces::components::COMPONENTS,
    ComponentKinds {
        is_kind: crate::boards::is_kind,
        is_default: crate::boards::is_default,
        declare: crate::boards::declare,
        forget: crate::boards::forget,
        starting: crate::boards::starting_settings,
        seeded: crate::boards::SEEDED,
        seed_ops: crate::boards::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::boards::is_call,
        is_default: crate::boards::is_call,
        declare: crate::boards::declare,
        forget: crate::boards::forget,
        starting: crate::boards::starting_settings,
        seeded: crate::boards::CALL_SEEDED,
        seed_ops: crate::boards::call_ops,
    },
    ComponentKinds {
        is_kind: crate::life::is_kind,
        is_default: crate::life::is_default,
        declare: crate::life::declare,
        forget: crate::life::forget,
        starting: crate::life::starting_settings,
        seeded: crate::life::SEEDED,
        seed_ops: crate::life::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::trust::is_kind,
        is_default: crate::trust::is_default,
        declare: crate::trust::declare,
        forget: crate::trust::forget,
        starting: crate::trust::starting_settings,
        seeded: crate::trust::SEEDED,
        seed_ops: crate::trust::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::instinct::is_kind,
        is_default: crate::instinct::is_default,
        declare: crate::instinct::declare,
        forget: crate::instinct::forget,
        starting: crate::instinct::starting_settings,
        seeded: crate::instinct::SEEDED,
        seed_ops: crate::instinct::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::records::is_kind,
        is_default: crate::records::is_default,
        declare: crate::records::declare,
        forget: crate::records::forget,
        starting: crate::records::starting_settings,
        seeded: crate::records::SEEDED,
        seed_ops: crate::records::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::effect_editor::is_kind,
        is_default: crate::effect_editor::is_default,
        declare: crate::effect_editor::declare,
        forget: crate::effect_editor::forget,
        starting: crate::effect_editor::starting_settings,
        seeded: crate::effect_editor::SEEDED,
        seed_ops: crate::effect_editor::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::files::is_kind,
        is_default: crate::files::is_default,
        declare: crate::files::declare,
        forget: crate::files::forget,
        starting: crate::files::starting_settings,
        seeded: crate::files::SEEDED,
        seed_ops: crate::files::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::ide::is_kind,
        is_default: crate::ide::is_default,
        declare: crate::ide::declare,
        forget: crate::ide::forget,
        starting: crate::ide::starting_settings,
        seeded: crate::ide::SEEDED,
        seed_ops: crate::ide::seed_ops,
    },
    ComponentKinds {
        is_kind: crate::insight::is_kind,
        is_default: crate::insight::is_default,
        declare: crate::insight::declare,
        forget: crate::insight::forget,
        starting: crate::insight::starting_settings,
        seeded: crate::insight::SEEDED,
        seed_ops: crate::insight::seed_ops,
    },
];

/// The ops that give saved workspace `workspace` the default elements of every component crate that has
/// not given it them yet (none for a workspace the scene does not hold).
pub fn seed_components(scene: &Scene, workspace: Pid) -> Vec<SceneOp> {
    if !scene.workspaces.contains_key(&workspace) {
        return Vec::new();
    }
    let corner = crate::elements::saved(scene, workspace)
        .into_iter()
        .find(|e| e.kind == lince_workspace::Kind::CornerMark)
        .map(|e| e.pid);
    COMPONENTS
        .iter()
        .filter(|t| {
            !scene
                .settings
                .contains_key(&(workspace, Text::from(t.seeded)))
        })
        .flat_map(|t| (t.seed_ops)(workspace, corner))
        .collect()
}

/// The store's catalogue as the edit panel lists it.
pub fn catalogue() -> Vec<StoreKind> {
    KINDS
        .iter()
        .map(|e| StoreKind {
            kind: Arc::from(e.kind),
            name: Arc::from(e.name),
            description: Arc::from(e.description),
            size: e.size,
            group: e.group,
        })
        .collect()
}

/// A new composition's document: one line of text, valid by construction.
pub fn starter_composition() -> Arc<str> {
    let doc = composition::Document {
        format: composition::FORMAT.to_string(),
        composition: composition::Composition {
            name: "Composition".into(),
            parts: vec![composition::Part {
                settings: Default::default(),
                id: "title".into(),
                position: [24, 24],
                size: [480, 40],
                component: composition::Component::Text {
                    text: "A new composition: add parts in the edit panel".into(),
                },
                events: Vec::new(),
            }],
            origin: None,
        },
    };
    Arc::from(serde_json::to_string(&doc).unwrap_or_default())
}

/// The settings a new item of `kind` starts with.
pub(crate) fn starting_settings(kind: &str) -> Vec<(Text, Value)> {
    match kind {
        crate::demeter::KIND => crate::demeter::starting_settings(),
        "composition" => vec![(
            Text::from(COMPOSITION_BODY),
            Value::Text(Text::from(&*starter_composition())),
        )],
        k => COMPONENTS
            .iter()
            .find(|t| (t.is_kind)(k))
            .map_or_else(Vec::new, |t| (t.starting)(k)),
    }
}

/// An item of one of the store's kinds on the canvas (a Sand, EM71): its Stage workspace, its kind
/// and its natural size.
#[derive(Clone, Copy, Debug)]
pub struct Sand {
    pub ws: u8,
    pub item: ItemId,
    pub entry: Entry,
    pub size: [f32; 2],
}

/// The Program's components in Content's World, for declarations made with only the World.
pub struct Placing {
    pub components: Components,
    pub workspace: Workspace,
    /// The Stage workspace the canvas shows (the elements' toolbar follows its zoom); it follows
    /// the shown workspace (P-44).
    pub canvas: std::cell::Cell<u8>,
    /// Where additions go, and the view whose centre they start from.
    pub adder: Option<Adder>,
    pub view: u32,
    /// The store's items declared so far, in order: the panel's `placed` lists the shown
    /// workspace's (P-48).
    pub sands: std::cell::RefCell<Vec<Sand>>,
}

/// The panel's `placed` for Stage workspace `ws` (EM71): its Sands in the order they came, each
/// named "{kind} {n}" by its kind's count.
pub fn placed_of(sands: &[Sand], ws: u8) -> Vec<PlacedItem> {
    let mut counts: Vec<(&str, u32)> = Vec::new();
    sands
        .iter()
        .filter(|s| s.ws == ws)
        .map(|s| {
            let n = match counts.iter_mut().find(|(k, _)| *k == s.entry.kind) {
                Some(c) => {
                    c.1 += 1;
                    c.1
                }
                None => {
                    counts.push((s.entry.kind, 1));
                    1
                }
            };
            PlacedItem {
                item: s.item,
                name: Arc::from(format!("{} {n}", s.entry.name)),
                size: s.size,
                has_text: s.entry.kind == "composition",
            }
        })
        .collect()
}

/// Sets the panel's `placed` from the shown workspace's Sands.
pub fn set_placed(w: &mut World) {
    let Some(p) = w.ext::<Placing>() else { return };
    let placed = placed_of(&p.sands.borrow(), p.canvas.get());
    let m = p.workspace.model();
    w.set(m.placed, placed);
}

/// Items removed: they leave the Sands, the component crates' records and the saved view state's watch.
pub fn forget(w: &mut World, items: &[ItemId]) {
    for t in COMPONENTS {
        (t.forget)(w, items);
    }
    crate::saving::forget(w, items);
    crate::canvas_host::inspector::forget(w, items);
    crate::areas::forget(w, items);
    crate::theme::forget(w, items);
    crate::containers::forget(w, items);
    let Some(p) = w.ext::<Placing>() else { return };
    let before = p.sands.borrow().len();
    p.sands.borrow_mut().retain(|s| !items.contains(&s.item));
    if p.sands.borrow().len() != before {
        set_placed(w);
    }
}

impl std::fmt::Debug for Placing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Placing")
            .field("canvas", &self.canvas)
            .field("view", &self.view)
            .finish_non_exhaustive()
    }
}

/// The text of setting `key` among `settings`.
fn text_setting<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a str> {
    settings
        .iter()
        .find(|(k, _)| &**k == key)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                Some(&**t)
            } else {
                None
            }
        })
}

/// The component a native kind is built with, from its settings; `None` for a kind the Program does
/// not build (it shows as its summary).
fn component_kind(w: &mut World, kind: &str, settings: &[(Text, Value)]) -> Option<Kind> {
    Some(match kind {
        "composition" => Kind::Composition(CompositionDef {
            body: Arc::from(
                text_setting(settings, COMPOSITION_BODY)
                    .map_or_else(|| starter_composition().to_string(), str::to_string),
            ),
        }),
        "castles" => Kind::Castles,
        "organ" => Kind::Organ(OrganDef { sub: w.own_sub() }),
        "todo" => Kind::Todo(crate::component_settings::todo_def(settings, w.own_sub())),
        "kanban" => Kind::Kanban(crate::component_settings::kanban_def(settings, w.own_sub())),
        _ => return None,
    })
}

/// Declares an added or restored placement shown by item `item`: a default element with the
/// workspace components, a native component with its kind, a Protein Area from its settings (its own
/// subscription); anything else shows as its summary. A member of an Area needs nothing: the
/// Stage bound it to its row, and the Area's cards are Content's. An item of the canvas shown.
pub fn declare(w: &mut World, item: ItemId, n: &NewItem) {
    declare_in(w, item, n, None);
}

/// [`declare`] for an item of Stage workspace `ws` (`None`: the one the canvas shows); one of the
/// store's kinds joins the Sands the panel lists (P-48).
pub fn declare_in(w: &mut World, item: ItemId, n: &NewItem, ws: Option<u8>) {
    crate::areas::placed(w, item, n.placement.pid);
    if let Some(source) = crate::practice::item_source(w, n.placement.workspace, &n.settings) {
        w.store.cell_sources.insert(item, source);
    }
    crate::spaces::components::surface::restore(w, item, n, ws);
    declare_base(w, item, n, ws);
    crate::canvas_host::inspector::remember(w, item, n);
    crate::canvas_host::native_parts::decorate(w, item, n);
}
fn declare_base(w: &mut World, item: ItemId, n: &NewItem, ws: Option<u8>) {
    if crate::canvas_host::physical::declare(w, item, n)
        || crate::canvas_host::kanban::declare(w, item, n)
        || crate::canvas_host::balloon::declare(w, item, n)
        || crate::canvas_host::topology::declare(w, item, n)
    {
        return;
    }
    let Some(p) = w.ext::<Placing>() else { return };
    let title = n.placement.summary.title.to_string();
    crate::fiote::restore_colors(w, item, &n.settings);
    match &n.placement.content {
        Content::Native { kind } if &**kind == "editor" => {
            if let Some(source) = text_setting(&n.settings, EDITOR_SOURCE) {
                let syntax = if source.ends_with(".rs") {
                    editor::Syntax::Rust
                } else {
                    editor::Syntax::Plain
                };
                let def = editor::EditorDef {
                    doc: Arc::from(source),
                    text: Arc::from(""),
                    syntax,
                    tab: 4,
                    face: w.mono_face,
                    size: EDITOR_SIZE,
                };
                let doc = p.components.docs.open_file(w, &def, Arc::from(source));
                w.add_item(item, &title, editor::editor(doc, def.face, def.size));
                let (docs, kept) = (p.components.docs.clone(), Arc::<str>::from(source));
                crate::saving::watch(
                    w,
                    item,
                    n.placement.pid,
                    &n.settings,
                    Rc::new(move |_: &mut World, item| match docs.picked(item) {
                        Some(def) => crate::component_settings::settings_of(
                            &Kind::Editor(def),
                            EDITOR_SOURCE,
                        ),
                        None => vec![(Text::from(EDITOR_SOURCE), Value::Text(Text::from(&*kept)))],
                    }),
                );
            }
        }
        Content::Native { kind } => {
            let at = ws.unwrap_or(p.canvas.get());
            let declared = if let Some(k) = crate::elements::kind_of(kind) {
                p.workspace.declare(w, item, k, &title, p.canvas.get());
                false
            } else if let Some(t) = COMPONENTS.iter().find(|t| (t.is_kind)(kind)) {
                (t.declare)(w, item, kind, &title, &n.settings, n.placement.pid, at)
            } else if &**kind == crate::terminal::KIND {
                let def = crate::terminal::open(item);
                p.components
                    .declare(w, item, &title, Kind::TerminalCastle(def));
                true
            } else if let Some(k) = component_kind(w, kind, &n.settings) {
                let watched = matches!(k, Kind::Todo(_) | Kind::Kanban(_));
                p.components.declare(w, item, &title, k);
                if watched {
                    let components = p.components.clone();
                    crate::saving::watch(
                        w,
                        item,
                        n.placement.pid,
                        &n.settings,
                        Rc::new(move |w: &mut World, item| {
                            components.settings(w, item).map_or_else(Vec::new, |k| {
                                crate::component_settings::settings_of(&k, EDITOR_SOURCE)
                            })
                        }),
                    );
                }
                true
            } else {
                false
            };
            if declared && w.is_inert(item) {
                crate::theme::declared(w, item, n.placement.pid, kind, &n.settings);
            } else if declared && let Some(entry) = KINDS.iter().find(|e| e.kind == &**kind) {
                p.sands.borrow_mut().push(Sand {
                    ws: at,
                    item,
                    entry: *entry,
                    size: n.placement.natural,
                });
                crate::theme::declared(w, item, n.placement.pid, kind, &n.settings);
                crate::item_properties::declared(w, item, n.placement.pid, &n.settings);
                crate::containers::declared(w, item, n.placement.pid, &n.settings);
                if at == p.canvas.get() {
                    set_placed(w);
                }
            }
        }
        Content::Area => {
            if crate::canvas_host::kanban::declare_region(w, item, n, ws.unwrap_or(p.canvas.get()))
            {
                return;
            }
            let sub = w.own_sub();
            if crate::records::declare_drawn_protein(w, item, n, ws.unwrap_or(p.canvas.get()), sub)
            {
                return;
            }
            if let Some(def) = crate::components::protein_def_of(
                &title,
                |key| n.settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v),
                sub,
                crate::fixtures::CARD,
            ) {
                crate::boards::note_area(
                    w,
                    ws.unwrap_or(p.canvas.get()),
                    item,
                    n.placement.pid,
                    &title,
                    &def.query,
                );
                p.components
                    .declare(w, item, &title, Kind::ProteinArea(def));
                crate::records::area_declared(w, item, &n.settings);
            } else if crate::areas::is_drawn(&n.settings) {
                crate::areas::declare(w, item, n, ws.unwrap_or(p.canvas.get()));
            }
        }
        Content::Model { source } => {
            if let Some(assets) = crate::sands::assets(w) {
                crate::model_picture::declare(w, item, &title, assets, source, n.placement.natural);
            }
        }
        _ => {}
    }
}

/// Adds one item of the store's `kind` at the centre of the view, as one user action; false for a
/// kind the store does not offer.
pub fn add_item(w: &mut World, kind: &str) -> bool {
    let Some(e) = KINDS.iter().find(|e| e.kind == kind) else {
        return false;
    };
    if kind == crate::records::RELATION {
        return add(w, vec![crate::records::relation_area()]);
    }
    if kind == "kanban" {
        let (items, group) = crate::canvas_host::kanban::store_board();
        return add_grouped(w, items, vec![group], None);
    }
    if kind == crate::fiote::KIND {
        let (items, group) = crate::fiote::placed(e.name, starting_settings(e.kind));
        return add_grouped(w, items, vec![group], None);
    }
    if kind == crate::files::COMMAND {
        return crate::files::add_command(w, e.name, starting_settings(e.kind));
    }
    add(w, vec![native_item(e)])
}

/// The same default settings, name and dimensions for manual and approved
/// conversational placement. Special multi-item and command entries stay
/// on their dedicated paths in `add_item`.
pub(crate) fn native_item(e: &Entry) -> NewItem {
    NewItem {
        placement: adding::new_placement(
            Content::Native {
                kind: Text::from(e.kind),
            },
            [0.0, 0.0],
            e.size,
            e.name,
        ),
        area: None,
        settings: starting_settings(e.kind),
    }
}

/// [`add_item`] for a native kind placed under another title, so a second placement of the same
/// kind is told apart by name (the driver's background room for a mixed measurement).
pub fn add_item_titled(w: &mut World, kind: &str, title: &str) -> bool {
    let Some(e) = KINDS.iter().find(|e| e.kind == kind) else {
        return false;
    };
    let n = NewItem {
        placement: adding::new_placement(
            Content::Native {
                kind: Text::from(e.kind),
            },
            [0.0, 0.0],
            e.size,
            title,
        ),
        area: None,
        settings: starting_settings(e.kind),
    };
    add(w, vec![n])
}

/// Adds `items` at the centre of the view through the Stage thread; Content declares each once it
/// is placed.
pub fn add(w: &mut World, items: Vec<NewItem>) -> bool {
    add_at(w, items, None)
}

/// [`add`], with the items' offsets starting from `at` of the canvas's world (where something was
/// dropped) instead of the view's centre.
pub fn add_at(w: &mut World, items: Vec<NewItem>, at: Option<[f64; 2]>) -> bool {
    add_grouped(w, items, Vec::new(), at)
}

/// [`add`], with the items' offsets starting from the centre of item `near` (a Castle a component
/// opens from its own) instead of the view's centre; from the view's centre when the Stage shows
/// no such item.
pub fn add_near(w: &mut World, items: Vec<NewItem>, near: ItemId) -> bool {
    hand_over(w, items, Vec::new(), move |adder, request| {
        adder.send_near(near, request)
    })
}

/// [`add_near`], with the groups the items name added in the same step (a Castle and its Area of
/// influence placed beside the element they come from).
pub fn add_grouped_near(
    w: &mut World,
    items: Vec<NewItem>,
    groups: Vec<lince_scene::Group>,
    near: ItemId,
) -> bool {
    hand_over(w, items, groups, move |adder, request| {
        adder.send_near(near, request)
    })
}

/// [`add_at`], with the groups the items name added in the same step.
pub fn add_grouped(
    w: &mut World,
    items: Vec<NewItem>,
    groups: Vec<lince_scene::Group>,
    at: Option<[f64; 2]>,
) -> bool {
    hand_over(w, items, groups, move |adder, request| {
        adder.send_at(at, request)
    })
}

/// Hands the items and groups to the Stage thread through `how`; each item added is declared.
fn hand_over(
    w: &mut World,
    mut items: Vec<NewItem>,
    groups: Vec<lince_scene::Group>,
    how: impl FnOnce(&adding::Adder, Request) -> bool,
) -> bool {
    let Some(p) = w.ext::<Placing>() else {
        return false;
    };
    let Some(adder) = p.adder.clone() else {
        return false;
    };
    if let Some(source) =
        crate::workspace::active(w).and_then(|pid| crate::practice::source(w, pid))
    {
        for item in &mut items {
            if !item
                .settings
                .iter()
                .any(|(key, _)| &**key == crate::practice::KEY)
            {
                item.settings
                    .push((crate::practice::KEY.into(), Value::Text(source.clone())));
            }
        }
    }
    let kept = items.clone();
    how(
        &adder,
        Request {
            items,
            groups,
            world: Default::default(),
            view: p.view,
            poster: w.poster(),
            done: Box::new(move |w: &mut World, ids: &[Option<ItemId>]| {
                for (n, id) in kept.iter().zip(ids) {
                    if let Some(item) = *id {
                        declare(w, item, n);
                        match &n.placement.content {
                            Content::Area => w.report_operation(item, "place an Area"),
                            Content::Native { kind } if KINDS.iter().any(|e| e.kind == &**kind) => {
                                w.report_operation(item, "place a Sand")
                            }
                            _ => {}
                        }
                    }
                }
            }),
        },
    )
}

/// The placements of workspace `ws` restored through the additions' path (P-36), bottom to top:
/// native items of the kinds the store adds and of every kind a component crate builds — its default
/// elements (the boards' notification elements, P-69) and what its events place (a Record's full
/// view, an effect's editor; P-78) —, Protein Areas other than `skip` (the relation Area, placed
/// its own way with the default elements) and those Areas' saved members. Positions are where
/// they were saved: place them from the origin.
pub fn restorable(scene: &Scene, ws: Pid, skip: Pid) -> Vec<NewItem> {
    let Some(w) = scene.workspaces.get(&ws) else {
        return Vec::new();
    };
    let protein = |pid: Pid| {
        pid != skip
            && matches!(
                scene.settings.get(&(pid, Text::from("area.protein"))),
                Some(Value::Text(_))
            )
    };
    let drawn = |pid: Pid| {
        pid != skip
            && matches!(
                scene.settings.get(&(pid, Text::from(crate::areas::DRAWN))),
                Some(Value::Bool(true))
            )
    };
    let areas: BTreeSet<Pid> = w
        .z_order
        .iter()
        .copied()
        .filter(|pid| scene.areas.contains_key(pid) && (protein(*pid) || drawn(*pid)))
        .collect();
    w.z_order
        .iter()
        .filter_map(|pid| scene.placements.get(pid))
        .filter(|p| match &p.content {
            Content::Native { kind } => {
                KINDS.iter().any(|e| e.kind == &**kind)
                    || COMPONENTS
                        .iter()
                        .any(|t| (t.is_default)(kind) || (t.is_kind)(kind))
                    || (&**kind == "editor"
                        && scene
                            .settings
                            .contains_key(&(p.pid, Text::from(EDITOR_SOURCE))))
            }
            Content::Area => areas.contains(&p.pid),
            Content::Member { owner, .. } => areas.contains(owner),
            _ => false,
        })
        .map(|p| NewItem {
            placement: p.clone(),
            area: scene.areas.get(&p.pid).cloned(),
            settings: scene
                .settings_of(p.pid)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        })
        .collect()
}

/// The library's connection to other Organs (`organ::RemoteOrgan`): the sync components' Organ
/// connections (connect, log in, a Protein read there), one panel per library item; what fails
/// becomes the library's status. A contact's UID is the adapter's for its Record.
fn remote_organs(w: &mut World, organ: Rc<lince_components::organ::Organ>) {
    use lince_components::organ::{RemoteAsk, RemoteOrgan};
    use lince_sync::workspace::Command;
    type Panels = std::cell::RefCell<
        std::collections::BTreeMap<ItemId, (Rc<lince_sync::Panel>, Rc<std::cell::Cell<bool>>)>,
    >;
    let panels: Rc<Panels> = Rc::default();
    let ask = Rc::new(
        move |w: &mut World,
              item: ItemId,
              host: Arc<str>,
              ask: RemoteAsk,
              answer: Rc<dyn Fn(&mut World, &serde_json::Value)>| {
            let known = panels.borrow().get(&item).cloned();
            let (panel, answered) = known.unwrap_or_else(|| {
                let root = w.rt.root();
                let panel = w.within(root, |w| {
                    lince_sync::Panel::new(w, item, lince_sync::Page::Workspace)
                });
                let answered = Rc::new(std::cell::Cell::new(false));
                let (status, o, heard) = (panel.status, organ.clone(), answered.clone());
                w.within(root, |w| {
                    w.effect(move |w| {
                        let s = w.get(status);
                        if heard.replace(false) || s.is_empty() || &*s == "Working…" {
                            return;
                        }
                        w.untrack(|w| w.set(o.status, Some(s)));
                    })
                });
                panels
                    .borrow_mut()
                    .insert(item, (panel.clone(), answered.clone()));
                (panel, answered)
            });
            let host = host.to_string();
            let request = match ask {
                RemoteAsk::Connect => Command::Connect {
                    host,
                    catalogue: false,
                },
                RemoteAsk::Login { username, password } => Command::Login {
                    host,
                    username,
                    password,
                    catalogue: false,
                },
                RemoteAsk::Query(query) => Command::Protein { host, query },
                RemoteAsk::Act(action) => Command::Component { host, action },
            };
            panel.call(w, lince_sync::Request::Workspace(request), move |w, v| {
                answered.set(true);
                answer(w, v);
            });
        },
    );
    let uid = Rc::new(|w: &World, record: lince_content::bus::RecordId| {
        let ids = w.ext::<crate::canvas_host::balloon::LocalIds>()?;
        let book = ids.0.lock().ok()?;
        book.uid(record).map(|u| Arc::<str>::from(&**u))
    });
    w.set_ext(Rc::new(RemoteOrgan { ask, uid }));
}

/// Carries out the Organ library's outbox at the end of each Content turn: Add places a
/// composition item with the component's document (CC13 through P-36).
pub fn organ_drain(w: &mut World, organ: Rc<lince_components::organ::Organ>) {
    remote_organs(w, organ.clone());
    w.on_turn_end(Rc::new(move |w: &mut World| {
        for op in organ.take_ops() {
            match op {
                OrganOp::Add { name, body } => {
                    let e = COMPOSITION;
                    let n = NewItem {
                        placement: adding::new_placement(
                            Content::Native {
                                kind: Text::from(e.kind),
                            },
                            [0.0, 0.0],
                            e.size,
                            &name,
                        ),
                        area: None,
                        settings: vec![(
                            Text::from(COMPOSITION_BODY),
                            Value::Text(Text::from(&*body)),
                        )],
                    };
                    add(w, vec![n]);
                }
                OrganOp::Save { name, items } => {
                    let o = organ.clone();
                    let named = name.clone();
                    crate::canvas_host::compose::send(
                        w,
                        items,
                        name.to_string(),
                        Box::new(move |w, body| o.composed(w, None, &named, body)),
                    );
                }
                OrganOp::Replace {
                    record,
                    name,
                    items,
                } => {
                    let o = organ.clone();
                    let named = name.clone();
                    crate::canvas_host::compose::send(
                        w,
                        items,
                        name.to_string(),
                        Box::new(move |w, body| o.composed(w, Some(record), &named, body)),
                    );
                }
            }
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel's `placed` (P-48): the shown workspace's Sands in the order they came, named by
    /// their kind's count, compositions holding text.
    #[test]
    fn the_panel_names_the_shown_workspaces_sands_by_kind() {
        let e = |k: &str| *KINDS.iter().find(|e| e.kind == k).expect("a kind");
        let sand = |ws, item, kind, size| Sand {
            ws,
            item,
            entry: e(kind),
            size,
        };
        let sands = [
            sand(1, 10, "composition", [1.0, 2.0]),
            sand(2, 11, "composition", [1.0, 2.0]),
            sand(1, 12, "organ", [3.0, 4.0]),
            sand(1, 13, "composition", [5.0, 6.0]),
        ];
        let placed = placed_of(&sands, 1);
        assert_eq!(
            placed
                .iter()
                .map(|p| (p.item, p.name.to_string(), p.has_text))
                .collect::<Vec<_>>(),
            [
                (10, "Composition 1".to_string(), true),
                (12, "Organ 1".to_string(), false),
                (13, "Composition 2".to_string(), true)
            ]
        );
        assert_eq!(placed[2].size, [5.0, 6.0]);
        assert!(placed_of(&sands, 3).is_empty());
    }

    /// A restart brings back what a component crate's events placed, not only the store's kinds and the
    /// default elements (P-78): a Record's full view and an effect's editor are saved placements
    /// like any other; a kind nobody builds stays out.
    #[test]
    fn what_a_components_event_placed_is_restored_with_the_stores_kinds() {
        use lince_scene::{
            NewPlacement, NewWorkspace, Placement, Workspace as SavedWorkspace, WorldPos, ZAt,
        };
        let mut scene = Scene::new();
        let ws = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(ws, "Canvas", 0),
                settings: Vec::new(),
            })))
            .expect("a workspace");
        let kinds = [
            crate::effect_editor::KIND,
            crate::records::RECORD_VIEW,
            "composition",
            "nobody-builds-this",
        ];
        for kind in kinds {
            let placement = Placement::new(
                Pid::generate(),
                ws,
                Content::Native {
                    kind: Text::from(kind),
                },
                WorldPos::from_units([0.0, 0.0, 0.0]),
                [200.0, 100.0],
            );
            scene
                .apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                    placement,
                    at: ZAt::Top,
                    area: None,
                    settings: Vec::new(),
                })))
                .expect("a placement");
        }
        let restored: Vec<String> = restorable(&scene, ws, Pid::NIL)
            .iter()
            .filter_map(|n| {
                if let Content::Native { kind } = &n.placement.content {
                    Some(kind.to_string())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(restored, kinds[..kinds.len() - 1]);
    }

    #[test]
    fn a_composition_takes_its_default_size_and_a_valid_document() {
        let e = KINDS
            .iter()
            .find(|e| e.kind == "composition")
            .expect("the store offers compositions");
        assert_eq!(e.size, [1_000.0, 900.0], "CC11");
        let doc: composition::Document =
            serde_json::from_str(&starter_composition()).expect("the starter document parses");
        assert_eq!(doc.format, composition::FORMAT);
        assert_eq!(doc.composition.parts.len(), 1);
        assert!(
            catalogue()
                .iter()
                .all(|k| KINDS.iter().any(|e| &*k.kind == e.kind && k.size == e.size))
        );
        assert!(composition::decode(&starter_composition()).is_ok());
    }

    /// The batches the Stage and the extension save, for the test thread.
    struct ToTest(std::sync::mpsc::Sender<lince_scene::Batch>);

    impl lince_scene::BatchSink for ToTest {
        fn push(&mut self, batch: lince_scene::Batch) {
            let _ = self.0.send(batch);
        }
        fn pump(&mut self) -> bool {
            true
        }
    }

    /// Every item the Stage holds with a box: (item, centre, size).
    fn boxes(stage: &mut lince_stage::harness::StageHandle) -> Vec<(ItemId, [f64; 2], [f32; 2])> {
        let (tx, rx) = std::sync::mpsc::channel();
        for item in 0..512 {
            stage.send(lince_stage::stage::proto::StageCtl::ItemBox {
                item,
                reply: tx.clone(),
            });
        }
        (0..512)
            .filter_map(|item| {
                rx.recv_timeout(std::time::Duration::from_secs(2))
                    .ok()
                    .flatten()
                    .map(|(c, n)| (item, c, n))
            })
            .collect()
    }

    fn added(batch: &lince_scene::Batch) -> Vec<lince_scene::Placement> {
        batch
            .ops
            .iter()
            .filter_map(|op| {
                if let lince_scene::SceneOp::AddPlacement(np) = op {
                    Some(np.placement.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    /// P-36 and P-37 on the real Stage (null host, 800 × 480, the camera at (300, −200)) with
    /// Content: a composition from the store is placed at the camera's centre at 1,000 × 900 with a
    /// new persistent id, saved in one batch of the Program's undo range and declared in Content;
    /// saved as a Castle by the worker and added again, it comes back with a new id, as one more
    /// batch, and declared; restoring the saved scene after a restart places both where they were.
    #[test]
    fn a_store_item_and_a_castle_are_placed_saved_declared_and_restored() {
        use crate::adding::{Ext, SharedSink};
        use lince_scene::{NewWorkspace, SceneOp, Workspace as SavedWorkspace};
        use std::time::Duration;
        let mut scene = Scene::new();
        let ws = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(ws, "Canvas", 0),
                settings: Vec::new(),
            })))
            .expect("a workspace");
        let start = |scene: &Scene| {
            let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
            let (stage_ends, content_ends, dynamics) = lince_wire::channels().expect("rings");
            let cfg = lince_stage::harness::NullStageConfig {
                fonts: Some(fonts.clone()),
                ..Default::default()
            };
            let (tx, batches) = std::sync::mpsc::channel();
            let restored = restorable(scene, ws, Pid::NIL);
            let restoring = restored.clone();
            let (stage, grants, (adder, placed)) =
                lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                    let canvas = s.add_workspace();
                    let v = s.add_view(0, canvas);
                    s.set_camera(v, [300.0, -200.0], 1.0);
                    s.set_workspace_pid(canvas, ws);
                    let sink = SharedSink::new(Box::new(ToTest(tx)));
                    s.set_batch_sink(Box::new(sink.clone()));
                    let placed = crate::adding::place(s, canvas, [0.0, 0.0], &restoring);
                    let (ext, adder) =
                        Ext::new(None, canvas, ws, Some(sink)).expect("the extension");
                    ((adder, placed), ext)
                })
                .expect("the null host starts");
            (
                stage,
                grants,
                adder,
                placed,
                restored,
                content_ends,
                batches,
                dynamics,
                fonts,
            )
        };

        let (mut stage, grants, adder, _, _, content_ends, batches, _dyn, fonts) = start(&scene);
        let (go_tx, go_rx) = std::sync::mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let dir = tempfile::tempdir().expect("temp dir");
        let library = crate::castles::Library::new(dir.path());
        let shared_scene: std::sync::Arc<std::sync::Mutex<Scene>> =
            std::sync::Arc::new(std::sync::Mutex::new(scene.clone()));
        let read_from = shared_scene.clone();
        let worker_adder = adder.clone();
        let (declared_tx, declared) = std::sync::mpsc::channel::<usize>();
        let content = std::thread::spawn(move || {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let components = Components::install(&mut c.w);
            let workspace = Workspace::install(&mut c.w, lince_workspace::Env::default());
            c.w.set_ext(Rc::new(Placing {
                components,
                workspace,
                canvas: std::cell::Cell::new(0),
                adder: Some(adder),
                view: 0,
                sands: Default::default(),
            }));
            let worker = crate::castles::Worker::spawn(
                library,
                Box::new(move || read_from.lock().ok().map(|s| s.clone())),
                worker_adder,
                c.w.poster(),
                0,
                std::sync::Arc::new(move |w: &mut World, item: ItemId, n: &NewItem| {
                    declare(w, item, n);
                    let _ = declared_tx.send(w.items.len());
                }),
                Box::new(|| {}),
            )
            .expect("the worker");
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            c.w.set_ext(Rc::new(worker));
            c.run(content_ends, None);
        });
        go_tx
            .send(Box::new(|w: &mut World| {
                assert!(add_item(w, "composition"))
            }))
            .expect("posted");
        let batch = batches
            .recv_timeout(Duration::from_secs(10))
            .expect("the addition is saved");
        let first = added(&batch);
        assert_eq!(first.len(), 1);
        assert_ne!(batch.group & (1 << 63), 0, "the Program's undo range");
        let comp = &first[0];
        assert!(matches!(&comp.content, Content::Native { kind } if &**kind == "composition"));
        assert_eq!(comp.natural, [1_000.0, 900.0], "CC11");
        assert_eq!(comp.workspace, ws);
        assert_eq!(
            comp.pos.to_units(),
            [300.0, -200.0, 0.0],
            "at the camera's centre"
        );
        assert!(
            stage.settle(Duration::from_millis(200), Duration::from_secs(30)),
            "the screen rests"
        );
        let found: Vec<_> = boxes(&mut stage)
            .into_iter()
            .filter(|(_, _, n)| *n == [1_000.0, 900.0])
            .collect();
        assert_eq!(found.len(), 1, "one item of the composition's size");
        assert_eq!(found[0].1, [300.0, -200.0]);
        for op in &batch.ops {
            shared_scene
                .lock()
                .unwrap()
                .apply(op)
                .expect("the batch applies");
        }

        let pid = comp.pid;
        go_tx
            .send(Box::new(move |w: &mut World| {
                let worker = w.ext::<crate::castles::Worker>().expect("the worker");
                worker.send(crate::castles::Job::Save {
                    name: "Room".into(),
                    pids: vec![pid],
                });
            }))
            .expect("posted");
        let file = (0..200)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(25));
                crate::castles::Library::new(dir.path())
                    .list()
                    .ok()?
                    .into_iter()
                    .next()
            })
            .expect("the Castle file");
        assert_eq!((&*file.name, file.items), ("Room", 1));
        let f = file.file.clone();
        go_tx
            .send(Box::new(move |w: &mut World| {
                w.ext::<crate::castles::Worker>()
                    .expect("the worker")
                    .send(crate::castles::Job::Add { file: f });
            }))
            .expect("posted");
        let batch = batches
            .recv_timeout(Duration::from_secs(10))
            .expect("the Castle's addition is saved");
        let again = added(&batch);
        assert_eq!(again.len(), 1);
        assert_ne!(again[0].pid, pid, "a new id");
        assert_eq!(again[0].natural, [1_000.0, 900.0]);
        assert_eq!(
            again[0].pos.to_units(),
            [300.0, -200.0, 0.0],
            "the Castle's centre at the camera's"
        );
        assert!(
            declared.recv_timeout(Duration::from_secs(10)).is_ok(),
            "Content declared the Castle's item"
        );
        for op in &batch.ops {
            shared_scene
                .lock()
                .unwrap()
                .apply(op)
                .expect("the batch applies");
        }
        drop(go_tx);
        stage.stop().expect("a clean stop");
        content.join().expect("content stops");

        let scene = shared_scene.lock().unwrap().clone();
        let (mut stage, _grants, _adder, placed, restored, _ends, batches, _dyn, _fonts) =
            start(&scene);
        assert_eq!(restored.len(), 2);
        assert!(placed.iter().all(Option::is_some));
        assert!(
            stage.settle(Duration::from_millis(200), Duration::from_secs(30)),
            "the screen rests"
        );
        let found: Vec<_> = boxes(&mut stage)
            .into_iter()
            .filter(|(_, _, n)| *n == [1_000.0, 900.0])
            .collect();
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|(_, c, _)| *c == [300.0, -200.0]));
        assert!(batches.try_recv().is_err(), "restoring saves nothing");
        stage.stop().expect("a clean stop");
    }

    /// A Record's full view opened by a component's `open-record` comes back after a restart (round
    /// 12's finding, P-78), on the real Stage's null host with Content: the event places the view
    /// as one saved addition that names its Record; after a restart the saved scene restores it,
    /// the Stage places it where it was, and Content declares it again with the Record components.
    /// Before, only the store's kinds and the default elements were restored.
    #[test]
    fn a_record_view_opened_by_an_event_comes_back_after_a_restart() {
        use crate::adding::{Ext, SharedSink};
        use lince_scene::{NewWorkspace, Workspace as SavedWorkspace};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        let mut scene = Scene::new();
        let ws = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(ws, "Canvas", 0),
                settings: Vec::new(),
            })))
            .expect("a workspace");
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let catalogue = || -> Vec<(&'static str, u32)> {
            crate::fields::FIELDS
                .iter()
                .map(|(id, name)| (*name, *id))
                .collect()
        };
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let (tx, batches) = std::sync::mpsc::channel();
        let cfg = lince_stage::harness::NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let (stage, grants, adder) =
            lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                let canvas = s.add_workspace();
                let v = s.add_view(0, canvas);
                s.set_camera(v, [300.0, -200.0], 1.0);
                s.set_workspace_pid(canvas, ws);
                let sink = SharedSink::new(Box::new(ToTest(tx)));
                s.set_batch_sink(Box::new(sink.clone()));
                let (ext, adder) = Ext::new(None, canvas, ws, Some(sink)).expect("the extension");
                (adder, ext)
            })
            .expect("the null host starts");
        let (go_tx, go_rx) = std::sync::mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let content_fonts = fonts.clone();
        let content = std::thread::spawn(move || {
            let mut c =
                lince_content::content::Content::new(grants, content_fonts).expect("content");
            c.w.schema = lince_content::bus::FieldCatalogue::new(&catalogue());
            let components = Components::install(&mut c.w);
            let workspace = Workspace::install(&mut c.w, lince_workspace::Env::default());
            c.w.set_ext(Rc::new(Placing {
                components,
                workspace,
                canvas: std::cell::Cell::new(0),
                adder: Some(adder),
                view: 0,
                sands: Default::default(),
            }));
            crate::records::install(
                &mut c.w,
                Arc::new(Mutex::new(crate::adapter::rows::Interner::default())),
            );
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            c.run(content_ends, None);
        });
        go_tx
            .send(Box::new(|w: &mut World| {
                let (root, name) = (
                    w.rt.root(),
                    w.rt.event_name(lince_records::view::OPEN_RECORD),
                );
                w.emit(root, name, Rc::new(7u64));
            }))
            .expect("posted");
        let batch = batches
            .recv_timeout(Duration::from_secs(10))
            .expect("the view's addition is saved");
        let view = added(&batch);
        assert_eq!(view.len(), 1);
        assert!(
            matches!(&view[0].content, Content::Native { kind } if &**kind == crate::records::RECORD_VIEW)
        );
        assert_eq!(
            view[0].pos.to_units(),
            [300.0, -200.0, 0.0],
            "at the camera's centre"
        );
        for op in &batch.ops {
            scene.apply(op).expect("the batch applies");
        }
        drop(go_tx);
        stage.stop().expect("a clean stop");
        content.join().expect("content stops");

        let restored = restorable(&scene, ws, Pid::NIL);
        assert_eq!(restored.len(), 1, "what the event placed is restored");
        assert!(
            restored[0]
                .settings
                .iter()
                .any(|(k, v)| &**k == "record.id" && *v == Value::Int(7)),
            "{:?}",
            restored[0].settings
        );
        let (stage_ends, _content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let restoring = restored.clone();
        let cfg = lince_stage::harness::NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let (mut stage, _grants, placed) =
            lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                let canvas = s.add_workspace();
                s.add_view(0, canvas);
                s.set_workspace_pid(canvas, ws);
                let placed = crate::adding::place(s, canvas, [0.0, 0.0], &restoring);
                let (ext, _adder) = Ext::new(None, canvas, ws, None).expect("the extension");
                (placed, ext)
            })
            .expect("the null host starts");
        assert!(placed.iter().all(Option::is_some), "{placed:?}");
        assert!(
            stage.settle(Duration::from_millis(200), Duration::from_secs(30)),
            "the screen rests"
        );
        let found: Vec<_> = boxes(&mut stage)
            .into_iter()
            .filter(|(_, _, n)| *n == lince_records::view::SIZE)
            .collect();
        assert_eq!(found.len(), 1, "one item of the Record view's size");
        assert_eq!(found[0].1, [300.0, -200.0]);
        stage.stop().expect("a clean stop");
        let (c, block) = lince_content::harness::headless_content(fonts).expect("content");
        let mut d = lince_content::harness::StageDouble::new(c, block, [800.0, 480.0]);
        d.w().schema = lince_content::bus::FieldCatalogue::new(&catalogue());
        let components = Components::install(d.w());
        let workspace = Workspace::install(d.w(), lince_workspace::Env::default());
        d.w().set_ext(Rc::new(Placing {
            components,
            workspace,
            canvas: std::cell::Cell::new(0),
            adder: None,
            view: 0,
            sands: Default::default(),
        }));
        crate::records::install(
            d.w(),
            Arc::new(Mutex::new(crate::adapter::rows::Interner::default())),
        );
        declare(d.w(), 5, &restored[0]);
        assert!(
            d.w().items.contains_key(&5),
            "declared again as a Record view"
        );
    }
}
