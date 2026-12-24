mod logic;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lince_ailuros_package::manifest::Role;
use lince_ecad::kicad;

use crate::objects::{Discipline, Link, ObjectKey, ObjectRef, Quantity, Resolved, directory};
use crate::{Error, ProjectId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Family {
    pub id: &'static str,
    pub directory: &'static str,
    pub extensions: &'static [&'static str],
    pub role: Role,
    pub operations: &'static [&'static str],
}

pub(crate) fn matches_name(path: &str, pattern: &str) -> bool {
    if pattern.starts_with(['.', '/']) {
        path.ends_with(pattern)
    } else {
        path.rsplit('/').next() == Some(pattern)
    }
}

impl Family {
    pub fn claims(&self, path: &str) -> Option<usize> {
        let rest = path.strip_prefix(self.directory)?;
        self.extensions
            .iter()
            .filter_map(|pattern| match pattern.strip_suffix('/') {
                Some(prefix) => rest
                    .strip_prefix(prefix)
                    .filter(|tail| tail.starts_with('/') && tail.len() > 1)
                    .map(|_| pattern.len()),
                None if matches_name(path, pattern) => Some(pattern.len()),
                None => None,
            })
            .max()
    }

    pub fn discipline(&self) -> Option<Discipline> {
        crate::objects::discipline_of(self.directory)
    }
}

pub fn firmware_text(path: &str, bytes: &[u8]) -> bool {
    let Some((folder, file)) = path.strip_prefix("firmware/").and_then(|s| s.split_once('/')) else {
        return false;
    };
    !folder.is_empty()
        && (matches!(file, "Cargo.toml" | "Cargo.lock" | "build.rs" | ".cargo/config.toml")
            || (file.starts_with("src/") && file.ends_with(".rs")))
        && !bytes.contains(&0)
        && std::str::from_utf8(bytes).is_ok()
}

pub(crate) fn firmware_pins(path: &str, bytes: &[u8]) -> bool {
    let Some((folder, "pins.json")) = path.strip_prefix("firmware/").and_then(|s| s.split_once('/')) else {
        return false;
    };
    if folder.is_empty() || bytes.len() > 65_536 {
        return false;
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Document {
        schema: String,
        by_signal: std::collections::BTreeMap<String, Pad>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Pad {
        gpio: u8,
        role: String,
        net: Option<String>,
    }
    let Ok(doc) = serde_json::from_slice::<Document>(bytes) else {
        return false;
    };
    let mut used = std::collections::BTreeSet::new();
    doc.schema == "lince.pin-bindings/1" && doc.by_signal.len() <= 64
        && doc.by_signal.iter().all(|(signal, pin)| {
            !signal.is_empty() && signal.len() <= 64
                && signal.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                && matches!(pin.role.as_str(), "input" | "output" | "open-drain" | "analog" | "clock" | "reset")
                && pin.gpio <= 10 && (pin.role != "analog" || pin.gpio <= 4)
                && used.insert(pin.gpio)
                && pin.net.as_ref().is_none_or(|n| !n.is_empty() && n.len() <= 128 && !n.chars().any(char::is_control))
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Support {
    Writable,
    ReadOnly {
        reason: String,
    },
}

impl Support {
    pub fn writable(&self) -> bool {
        matches!(self, Support::Writable)
    }

    pub fn read_only(reason: impl Into<String>) -> Support {
        Support::ReadOnly {
            reason: reason.into(),
        }
    }
}

pub trait SourceHandler {
    fn family(&self) -> &'static Family;
    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error>;
    fn same_content_is_equivalent(&self) -> bool {
        false
    }
    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error>;
    fn support(&self, bytes: &[u8]) -> Support;
    fn support_at(&self, _path: &str, bytes: &[u8]) -> Support {
        self.support(bytes)
    }
}

#[derive(Default)]
pub(crate) struct Inspection<'a> {
    previous: Option<(&'static str, &'a [u8], Support)>,
}

impl<'a> Inspection<'a> {
    pub(crate) fn check(
        &mut self,
        handler: &dyn SourceHandler,
        path: &str,
        bytes: &'a [u8],
    ) -> (Result<(), Error>, Support) {
        let shared = handler.same_content_is_equivalent();
        if shared
            && let Some((family, prior, support)) = &self.previous
            && *family == handler.family().id
            && *prior == bytes
        {
            return (Ok(()), support.clone());
        }
        let valid = handler.validate(path, bytes);
        let support = handler.support_at(path, bytes);
        if shared && valid.is_ok() {
            self.previous = Some((handler.family().id, bytes, support.clone()));
        }
        (valid, support)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FamilyWriter {
    Native(&'static str),
    Installed(Discipline),
}

impl fmt::Display for FamilyWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FamilyWriter::Native(edit) => write!(f, "the native {edit} codec"),
            FamilyWriter::Installed(discipline) => write!(f, "the installed {discipline} writer"),
        }
    }
}

pub fn family_writer(family: &str) -> Option<FamilyWriter> {
    match family {
        "kicad-project"
        | "kicad-sheet"
        | "kicad-board"
        | "kicad-symbol-library"
        | "kicad-footprint"
        | "kicad-library-table" => Some(FamilyWriter::Native("sheet")),
        "assembly-model-selections" => Some(FamilyWriter::Native("model")),
        "assembly-scene" => Some(FamilyWriter::Native("scene")),
        "material-stock" => Some(FamilyWriter::Native("stock")),
        "assembly-service" => Some(FamilyWriter::Native("service")),
        "assembly-connectors" => Some(FamilyWriter::Native("connectors")),
        "component-record"
        | "component-substitution"
        | "experiment-mount"
        | "experiment-study"
        | "experiment-retention"
        | "experiment-producers"
        | "experiment-fmu"
        | "assembly-routing"
        | "material-layups"
        | "material-paths"
        | "assembly-removals"
        | "assembly-board-measurements" => Some(FamilyWriter::Native("source")),
        "kept-part"
        | "kept-part-file"
        | "bench-devices"
        | "bench-power"
        | "bench-cables"
        | "system"
        | "firmware-installation"
        | "firmware-enrollment" => Some(FamilyWriter::Native("source")),
        "requirement-set" => Some(FamilyWriter::Native("requirement")),
        "dependency-inventory" | "requirement-decisions" => {
            Some(FamilyWriter::Native("dependency"))
        }
        "bench-layout" | "bench-contacts" => Some(FamilyWriter::Installed(Discipline::Bench)),
        "assembly-bindings" => Some(FamilyWriter::Installed(Discipline::Assembly)),
        "experiment-recipe" => Some(FamilyWriter::Installed(Discipline::Experiments)),
        "material-set" => Some(FamilyWriter::Installed(Discipline::Materials)),
        "mechanical-features" => Some(FamilyWriter::Installed(Discipline::Mechanical)),
        "logic-source" | "fpga-choice"
        | "mechanical-opening"
        | "ecad-schema1"
        | "mechanical-step-import"
        | "material-evidence" => {
            Some(FamilyWriter::Native("source"))
        }
        "mechanical-step-export" | "mechanical-3mf-build" | "mechanical-solid-record" => None,
        "release-ipc2581" | "release-record" | "release-drawing" | "release-solid" => None,
        "experiment-rating-checks" => None,
        _ => None,
    }
}

pub struct Registry {
    handlers: BTreeMap<&'static str, Box<dyn SourceHandler>>,
}

impl Registry {
    pub fn empty() -> Registry {
        Registry {
            handlers: BTreeMap::new(),
        }
    }

    pub fn standard() -> Registry {
        let mut registry = Registry::empty();
        registry.register(Box::new(Kicad(&KICAD_PROJECT)));
        registry.register(Box::new(Kicad(&KICAD_SHEET)));
        registry.register(Box::new(Kicad(&KICAD_BOARD)));
        registry.register(Box::new(Kicad(&KICAD_SYMBOL_LIBRARY)));
        registry.register(Box::new(Kicad(&KICAD_FOOTPRINT)));
        registry.register(Box::new(Kicad(&KICAD_LIBRARY_TABLE)));
        registry.register(Box::new(Json(
            &BENCH_LAYOUT,
            &[crate::bench::LAYOUT_SCHEMA, EARLIER_LAYOUT_SCHEMA],
        )));
        registry.register(Box::new(Contacts));
        registry.register(Box::new(BenchDevices));
        registry.register(Box::new(crate::power::record::BenchPower));
        registry.register(Box::new(crate::cables::BenchCables));
        registry.register(Box::new(crate::system::SystemSource));
        registry.register(Box::new(FirmwareInstallation));
        registry.register(Box::new(FirmwareEnrollment));
        registry.register(Box::new(Json(
            &ASSEMBLY_BINDINGS,
            &[crate::bindings::SCHEMA, EARLIER_BINDINGS_SCHEMA],
        )));
        registry.register(Box::new(ModelSelections));
        registry.register(Box::new(Json(&ROUTING, &["ailuros.routing/1"])));
        registry.register(Box::new(Json(&LAYUPS, &["ailuros.layups/1"])));
        registry.register(Box::new(Json(&MATERIAL_PATHS, &["ailuros.material-paths/1"])));
        registry.register(Box::new(SceneSource));
        registry.register(Box::new(crate::removals::RemovalsSource));
        registry.register(Box::new(crate::board_measurements::MeasurementSource));
        registry.register(Box::new(crate::service::ServiceSource));
        registry.register(Box::new(logic::Logic));
        registry.register(Box::new(Json(&FPGA_CHOICE,&[crate::logic::CHOICE])));
        registry.register(Box::new(Json(&FPGA_PROGRAMMING,&[crate::logic::RECORD])));
        registry.register(Box::new(crate::stock::StockSource));
        registry.register(Box::new(crate::opening::OpeningSource));
        registry.register(Box::new(crate::schema1::OriginalSource));
        registry.register(Box::new(crate::exchange::ImportSource));
        registry.register(Box::new(crate::exchange::ExportSource));
        registry.register(Box::new(crate::exchange::BuildSource));
        registry.register(Box::new(crate::exchange::RecordSource));
        registry.register(Box::new(ConnectorSource));
        registry.register(Box::new(Json(&SUBSTITUTION, &["ailuros.substitution/1"])));
        registry.register(Box::new(Json(&COMPONENT_RECORD, &[lince_ecad::catalogue::component::SCHEMA])));
        registry.register(Box::new(KeptPart));
        registry.register(Box::new(KeptPartFile));
        registry.register(Box::new(crate::fmi::package::Archive));
        registry.register(Box::new(Json(&STUDY, &["ailuros.study/1"])));
        registry.register(Box::new(Json(&DIVIDER_REPEAT, &[crate::study::divider::SCHEMA])));
        registry.register(Box::new(Json(&PHYSICAL_CRITERION, &["ailuros.physical-trial/1"])));
        registry.register(Box::new(Json(&PHYSICAL_READING, &["ailuros.physical-reading/1"])));
        registry.register(Box::new(Json(&STUDY_ATTEMPT, &["ailuros.study-attempt/1"])));
        registry.register(Box::new(Json(&RETENTION, &[crate::study::portable::CHOICE])));
        registry.register(Box::new(Json(&PRODUCERS, &["ailuros.producing-tools/1"])));
        registry.register(Box::new(Json(&FIELD, &["ailuros.field/1"])));
        registry.register(Box::new(Json(&MOUNT, &["ailuros.mount/1"])));
        registry.register(Box::new(Json(&MOUNT_FIELDS, &["ailuros.mount-fields/1"])));
        registry.register(Box::new(Json(&EXPERIMENT_RECIPE, &[])));
        registry.register(Box::new(RatingChecks));
        registry.register(Box::new(Json(
            &DEPENDENCY_INVENTORY,
            &["ailuros.dependencies/1"],
        )));
        registry.register(Box::new(RequirementSet));
        registry.register(Box::new(Json(&ACCEPTANCE_PLANS, &["ailuros.acceptance/1","ailuros.correction/1"])));
        registry.register(Box::new(Json(&ACCEPTANCE_RUNS, &["ailuros.acceptance-observation/1","ailuros.rechecked/1","ailuros.independent-repair/1"])));
        registry.register(Box::new(Json(
            &REQUIREMENT_DECISIONS,
            &["ailuros.decisions/1"],
        )));
        registry.register(Box::new(Json(&MATERIAL_SET, &["ailuros.materials/1"])));
        registry.register(Box::new(crate::material_evidence::MaterialEvidence));
        registry.register(Box::new(Json(
            &MECHANICAL_FEATURES,
            &["ailuros.features/1"],
        )));
        registry.register(Box::new(ReleaseIpc2581));
        registry.register(Box::new(ReleaseDrawing));
        registry.register(Box::new(crate::exchange::Released));
        registry.register(Box::new(Json(&RELEASE_RECORD, &["ailuros.delivery/1","ailuros.kit/1","ailuros.operations/1","ailuros.capability/1"])));
        registry
    }

    pub fn register(&mut self, handler: Box<dyn SourceHandler>) {
        self.handlers.insert(handler.family().id, handler);
    }

    pub fn handler(&self, path: &str) -> Option<&dyn SourceHandler> {
        self.handlers
            .values()
            .filter_map(|handler| handler.family().claims(path).map(|len| (len, handler)))
            .max_by_key(|(len, _)| *len)
            .map(|(_, handler)| handler.as_ref())
    }

    pub fn family_of(&self, path: &str) -> Option<&'static str> {
        self.handler(path).map(|handler| handler.family().id)
    }

    pub fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        match self.handler(path) {
            Some(handler) => handler.validate(path, bytes),
            None => Ok(()),
        }
    }

    pub fn support(&self, path: &str, bytes: &[u8]) -> Support {
        match self.handler(path) {
            Some(handler) => handler.support_at(path, bytes),
            None if firmware_text(path, bytes) || firmware_pins(path, bytes) => Support::Writable,
            None => Support::read_only(format!(
                "{path} belongs to no known source family, so it is kept exactly as it arrived"
            )),
        }
    }

    pub fn families(&self) -> Vec<&'static Family> {
        self.handlers
            .values()
            .map(|handler| handler.family())
            .collect()
    }

    pub fn role_of(&self, path: &str) -> Role {
        self.handler(path)
            .map(|handler| handler.family().role)
            .unwrap_or(Role::Source)
    }
}

impl Default for Registry {
    fn default() -> Registry {
        Registry::standard()
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("families", &self.handlers.keys().collect::<Vec<_>>())
            .finish()
    }
}

pub static KICAD_PROJECT: Family = Family {
    id: "kicad-project",
    directory: "electronics/",
    extensions: &[".kicad_pro"],
    role: Role::Source,
    operations: &[
        "read",
        "set-sheets",
        "set-title",
        "set-library-table",
        "set-text-variable",
    ],
};

pub static KICAD_SHEET: Family = Family {
    id: "kicad-sheet",
    directory: "electronics/",
    extensions: &[".kicad_sch"],
    role: Role::Source,
    operations: &[
        "read",
        "place-symbol",
        "remove-symbol",
        "set-value",
        "set-reference",
        "wire",
        "label",
        "set-sheet-title",
        "edit-hierarchy",
    ],
};

pub static KICAD_BOARD: Family = Family {
    id: "kicad-board",
    directory: "electronics/",
    extensions: &[".kicad_pcb"],
    role: Role::Source,
    operations: &[
        "read",
        "place-footprint",
        "move-footprint",
        "set-side",
        "route",
        "set-rule",
    ],
};

pub static KICAD_SYMBOL_LIBRARY: Family = Family {
    id: "kicad-symbol-library",
    directory: "electronics/",
    extensions: &[".kicad_sym"],
    role: Role::Source,
    operations: &["read", "add-symbol", "author-symbol", "set-pin", "set-property"],
};

pub static KICAD_FOOTPRINT: Family = Family {
    id: "kicad-footprint",
    directory: "electronics/",
    extensions: &[".kicad_mod"],
    role: Role::Source,
    operations: &["read", "author-footprint", "set-pad", "set-property"],
};

pub static KICAD_LIBRARY_TABLE: Family = Family {
    id: "kicad-library-table",
    directory: "electronics/",
    extensions: &["sym-lib-table", "fp-lib-table"],
    role: Role::Source,
    operations: &[
        "read",
        "add-entry",
        "remove-entry",
        "register-library-nickname",
    ],
};

pub static BENCH_LAYOUT: Family = Family {
    id: "bench-layout",
    directory: "bench/",
    extensions: &["layout.json"],
    role: Role::Source,
    operations: &["read", "add-hole", "set-group", "bend-jumper"],
};

pub static BENCH_CONTACTS: Family = Family {
    id: "bench-contacts",
    directory: "bench/",
    extensions: &["contacts.csv"],
    role: Role::Source,
    operations: &["read", "occupy", "vacate", "move-lead"],
};

pub static FIRMWARE_INSTALLATION: Family = Family {
    id: "firmware-installation",
    directory: "firmware/",
    extensions: &["/installation.json"],
    role: Role::Source,
    operations: &["read", "record-installation"],
};

pub static FIRMWARE_ENROLLMENT: Family = Family {
    id: "firmware-enrollment",
    directory: "firmware/",
    extensions: &["/enrollment.json"],
    role: Role::Source,
    operations: &["read", "record-enrollment"],
};

pub static BENCH_DEVICES: Family = Family {
    id: "bench-devices",
    directory: "bench/",
    extensions: &["devices.json"],
    role: Role::Source,
    operations: &["read", "bind-device"],
};

pub static ASSEMBLY_BINDINGS: Family = Family {
    id: "assembly-bindings",
    directory: "assembly/",
    extensions: &["bindings.json", "bindings/"],
    role: Role::Source,
    operations: &["read", "bind", "unbind"],
};

pub static ASSEMBLY_MODEL_SELECTIONS: Family = Family {
    id: "assembly-model-selections",
    directory: "assembly/",
    extensions: &["model-selections.json"],
    role: Role::Source,
    operations: &["read", "select-model", "set-override", "set-port"],
};

pub static ASSEMBLY_SCENE: Family = Family {
    id: "assembly-scene",
    directory: "assembly/",
    extensions: &["scene.json"],
    role: Role::Source,
    operations: &[
        "read",
        "define",
        "place",
        "install-unit",
        "remove-unit",
        "calibrate-installation",
        "record-wear",
        "mate",
        "harness",
    ],
};

pub static ASSEMBLY_CONNECTORS: Family = Family {
    id: "assembly-connectors",
    directory: "assembly/",
    extensions: &["connectors.json"],
    role: Role::Source,
    operations: &[
        "read",
        "define-connector",
        "remove-connector",
        "mate",
        "unmate",
        "propose-replacement",
    ],
};

pub static KEPT_PART: Family = Family {
    id: "kept-part",
    directory: crate::parts::DIRECTORY,
    extensions: &[crate::parts::CLOSURE, crate::parts::FORK],
    role: Role::Source,
    operations: &["read", "keep-part", "fork-part"],
};

pub static KEPT_PART_FILE: Family = Family {
    id: "kept-part-file",
    directory: crate::parts::DIRECTORY,
    extensions: &[".wrl", ".step", ".stp", ".lib"],
    role: Role::Source,
    operations: &["read", "attach-model"],
};

pub static EXPERIMENT_RECIPE: Family = Family {
    id: "experiment-recipe",
    directory: "experiments/",
    extensions: &[".json"],
    role: Role::Source,
    operations: &[
        "read",
        "set-stimulus",
        "set-probe",
        "set-solver",
        "set-tolerance",
    ],
};

pub static RATING_CHECKS: Family = Family {
    id: "experiment-rating-checks",
    directory: "experiments/",
    extensions: &[RATING_CHECKS_SUFFIX],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

pub const RATING_CHECKS_SUFFIX: &str = ".rating-checks.json";
pub const RATING_CHECKS_SCHEMA: &str = "ailuros.rating-checks/1";

struct RatingChecks;

impl RatingChecks {
    fn json() -> Json {
        Json(&RATING_CHECKS, &[RATING_CHECKS_SCHEMA])
    }
}

impl SourceHandler for RatingChecks {
    fn family(&self) -> &'static Family {
        &RATING_CHECKS
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        Self::json().validate(path, bytes)?;
        let refused = |reason: String| Error::Unsupported {
            what: path.to_owned(),
            reason,
        };
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|error| refused(error.to_string()))?;
        let schema = value.get("schema").and_then(serde_json::Value::as_str);
        if schema != Some(RATING_CHECKS_SCHEMA) {
            return Err(refused(format!(
                "the document declares {}, not {RATING_CHECKS_SCHEMA}",
                schema.unwrap_or("a schema that is not text")
            )));
        }
        if !value.get("checks").is_some_and(serde_json::Value::is_array) {
            return Err(refused("the document carries no list of checks".to_owned()));
        }
        Ok(())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        Self::json().resolve(project, bytes, key)
    }

    fn support(&self, bytes: &[u8]) -> Support {
        Self::json().support(bytes)
    }
}

static FPGA_CHOICE:Family=Family{
    id:"fpga-choice",directory:"requirements/",extensions:&["fpga/"],role:Role::Source,operations:&["read","select"],
};
static FPGA_PROGRAMMING:Family=Family{
    id:"fpga-programming",directory:"evidence/",extensions:&["fpga/"],role:Role::Evidence,operations:&["read","record"],
};
static ACCEPTANCE_PLANS:Family=Family{
    id:"acceptance-plan",directory:"requirements/",extensions:&["acceptance/","corrections/"],role:Role::Source,operations:&["read","freeze"],
};
static ACCEPTANCE_RUNS:Family=Family{
    id:"acceptance-interval",directory:"evidence/",extensions:&["acceptance/","rechecks/","reproduction/"],role:Role::Evidence,operations:&["read","record"],
};

pub static DEPENDENCY_INVENTORY: Family = Family {
    id: "dependency-inventory",
    directory: "requirements/",
    extensions: &["dependencies.json"],
    role: Role::Source,
    operations: &["read", "add-item", "remove-item", "record-decision"],
};

pub static REQUIREMENT_SET: Family = Family {
    id: "requirement-set",
    directory: "requirements/",
    extensions: &["requirements.json"],
    role: Role::Source,
    operations: &["read", "add-requirement", "trace", "untrace", "attach-evidence"],
};

pub static REQUIREMENT_DECISIONS: Family = Family {
    id: "requirement-decisions",
    directory: "requirements/",
    extensions: &["decisions.json"],
    role: Role::Source,
    operations: &["read", "record-decision", "invalidate"],
};

static SUBSTITUTION: Family = Family {
    id:"component-substitution",directory:"electronics/",extensions:&[".substitution.json"],role:Role::Source,
    operations:&["read","approve-substitution"],
};

static COMPONENT_RECORD: Family = Family {
    id:"component-record",directory:"electronics/",extensions:&[".component.json"],role:Role::Source,
    operations:&["read","record-component"],
};

static STUDY: Family = Family {
    id: "experiment-study",
    directory: "experiments/",
    extensions: &[".study.json"],
    role: Role::Source,
    operations: &["read", "configure-study"],
};

static DIVIDER_REPEAT: Family = Family {
    id: "divider-comparison",
    directory: "evidence/",
    extensions: &["/repeat-divider.comparison.json"],
    role: Role::Derived,
    operations: &["read", "repeat"],
};

static PHYSICAL_CRITERION: Family = Family {
    id: "experiment-physical-trial",
    directory: "experiments/",
    extensions: &["physical-trials/"],
    role: Role::Source,
    operations: &["read", "freeze"],
};

static PHYSICAL_READING: Family = Family {
    id: "physical-reading",
    directory: "evidence/",
    extensions: &["physical-trials/"],
    role: Role::Evidence,
    operations: &["read", "record"],
};

static STUDY_ATTEMPT: Family = Family {
    id: "experiment-attempt",
    directory: "experiments/",
    extensions: &["attempts/"],
    role: Role::Source,
    operations: &["read", "repeat"],
};

static PRODUCERS: Family = Family {
    id: "experiment-producers",
    directory: "experiments/",
    extensions: &["/producing-tools.json"],
    role: Role::Source,
    operations: &["read", "select-producer"],
};

static RETENTION: Family = Family {
    id: "experiment-retention",
    directory: "experiments/",
    extensions: &[".retention.json"],
    role: Role::Source,
    operations: &["read", "choose-result-retention"],
};

static FIELD: Family = Family {
    id: "experiment-field",
    directory: "experiments/",
    extensions: &[".field.json"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

static MOUNT: Family = Family {
    id: "experiment-mount",
    directory: "experiments/",
    extensions: &[".mount.json"],
    role: Role::Source,
    operations: &["read", "configure-mount"],
};

static MOUNT_FIELDS: Family = Family {
    id: "experiment-mount-fields",
    directory: "experiments/",
    extensions: &[".mount-fields.json"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

static ROUTING: Family = Family {
    id: "assembly-routing",
    directory: "assembly/",
    extensions: &["/routing.json"],
    role: Role::Source,
    operations: &["read", "route", "set-limits", "plan-assembly"],
};

static MATERIAL_PATHS: Family = Family {
    id: "material-paths",
    directory: "materials/",
    extensions: &["/paths.json"],
    role: Role::Source,
    operations: &["read", "use-property", "unlink"],
};

static LAYUPS: Family = Family {
    id: "material-layups",
    directory: "materials/",
    extensions: &["/layups.json"],
    role: Role::Source,
    operations: &["read", "assign", "compare-processes"],
};

pub static MATERIAL_SET: Family = Family {
    id: "material-set",
    directory: "materials/",
    extensions: &[".json"],
    role: Role::Source,
    operations: &["read", "set-property", "assign", "set-revision"],
};

pub static MECHANICAL_FEATURES: Family = Family {
    id: "mechanical-features",
    directory: "mechanical/",
    extensions: &[".json"],
    role: Role::Source,
    operations: &["read", "set-dimension", "reorder-operations", "set-anchor"],
};

pub static RELEASE_IPC2581: Family = Family {
    id: "release-ipc2581",
    directory: "release/",
    extensions: &[".xml"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

pub static RELEASE_RECORD: Family = Family {
    id: "release-record",
    directory: "release/",
    extensions: &["delivery.json","kit-list.json",".operations.json",".capabilities.json"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

struct ReleaseIpc2581;

impl ReleaseIpc2581 {
    fn read(path: &str, bytes: &[u8]) -> Result<(), Error> {
        let xml = std::str::from_utf8(bytes)
            .map_err(|error| Error::Refused(format!("{path} is not UTF-8 text: {error}")))?;
        lince_ecad::fabrication_review::readback_ipc2581(
            xml,
            lince_ecad::fabrication_review::ReadLimits::default(),
        )
        .map(|_| ())
        .map_err(|why| {
            Error::Refused(format!(
                "{path} does not read back as an IPC-2581 revision C delivery: {why}"
            ))
        })
    }
}

impl SourceHandler for ReleaseIpc2581 {
    fn family(&self) -> &'static Family {
        &RELEASE_IPC2581
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        ReleaseIpc2581::read(path, bytes)
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { path } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "a release-ipc2581 file resolves as the file itself only".to_owned(),
            });
        };
        ReleaseIpc2581::read(path, bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(project.clone(), Vec::new(), Discipline::Release, key.clone())?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match ReleaseIpc2581::read("release/*.xml", bytes) {
            Ok(()) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

pub static RELEASE_DRAWING: Family = Family {
    id: "release-drawing",
    directory: "release/",
    extensions: &[".svg"],
    role: Role::Derived,
    operations: &["read", "regenerate"],
};

pub const RELEASE_DRAWING_SCHEMA: &str = "ailuros.drawing/1";
const MAX_DRAWING_BYTES: usize = 4 << 20;

struct ReleaseDrawing;

impl ReleaseDrawing {
    fn dimension(source: &str) -> Result<String, String> {
        let mut words = source.split_whitespace();
        let feature = words.next().ok_or("it names no source feature")?;
        if !feature.contains('@')
            || !feature
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b))
        {
            return Err(format!("{feature} is no feature@revision"));
        }
        let values: Vec<f64> = words
            .map(|v| v.parse::<f64>().map_err(|_| format!("{v} is not millimetres")))
            .collect::<Result<_, _>>()?;
        let &[x, y, u, v, minus, plus] = values.as_slice() else {
            return Err("a dimension states four endpoint coordinates and two deviations".into());
        };
        let length = (u - x).hypot(v - y);
        if !values.iter().all(|n| n.is_finite() && n.abs() <= 1e8)
            || length <= 0.
            || minus < 0.
            || plus < 0.
            || minus > length
        {
            return Err("its edge or its tolerance interval is not valid".into());
        }
        let w = (u - x).abs() + 12.;
        let h = (y - v).abs() + 12.;
        let left = x.min(u) - 6.;
        let top = y.min(v) - 6.;
        Ok(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{left} {top} {w} {h}"><metadata>{source}</metadata><line id="edge" x1="{x}" y1="{y}" x2="{u}" y2="{v}" stroke="black"/><text x="{x}" y="{y}" font-size="3">{length} mm +{plus} / -{minus}</text></svg>"#
        ))
    }

    fn read(path: &str, bytes: &[u8]) -> Result<(), Error> {
        let refused = |reason: String| {
            Error::Refused(format!(
                "{path} is not an {RELEASE_DRAWING_SCHEMA} drawing: {reason}"
            ))
        };
        if bytes.len() > MAX_DRAWING_BYTES {
            return Err(refused(format!(
                "it holds {} bytes, more than the {MAX_DRAWING_BYTES} read",
                bytes.len()
            )));
        }
        let text = std::str::from_utf8(bytes).map_err(|error| refused(error.to_string()))?;
        let text=crate::release::sheet::source(text).map_err(&refused)?;
        let mut lines = text.lines();
        let root = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" data-schema=\"{RELEASE_DRAWING_SCHEMA}\" \
             data-sheet=\""
        );
        let sheet = lines
            .next()
            .and_then(|head| head.strip_prefix(root.as_str()))
            .and_then(|rest| rest.strip_suffix("\">"))
            .ok_or_else(|| refused("its first line is not the drawing's root".into()))?;
        if sheet.is_empty() || sheet.contains(['"', '<', '>']) {
            return Err(refused("its root names no sheet".into()));
        }
        let body: Vec<&str> = lines.collect();
        let Some((last, body)) = body.split_last() else {
            return Err(refused("it does not close".into()));
        };
        if *last != "</svg>" {
            return Err(refused("its last line is not </svg>".into()));
        }
        let (mut open, mut drawn, mut notes) = (false, 0usize, 0usize);
        for (n, line) in body.iter().enumerate() {
            let at = n + 2;
            if let Some(view) = line
                .strip_prefix("<g data-view=\"")
                .and_then(|rest| rest.strip_suffix("\">"))
            {
                if open || view.is_empty() || view.contains(['"', '<', '>']) {
                    return Err(refused(format!(
                        "line {at} opens a view inside another or names none"
                    )));
                }
                open = true;
            } else if *line == "</g>" {
                if !open {
                    return Err(refused(format!("line {at} closes no view")));
                }
                open = false;
            } else if let Some(source) = line
                .split_once("<metadata>")
                .and_then(|(_, rest)| rest.split_once("</metadata>"))
                .map(|(source, _)| source)
            {
                if !open {
                    return Err(refused(format!("line {at} is a dimension outside a view")));
                }
                let canonical = Self::dimension(source)
                    .map_err(|why| refused(format!("line {at}: {why}")))?;
                if canonical != *line {
                    return Err(refused(format!(
                        "line {at} is not the dimension its own source states: its drawn edge, \
                         length or deviations were changed"
                    )));
                }
                drawn += 1;
            } else if let Some(rest) = line.strip_prefix("<text data-note=\"") {
                notes += 1;
                let note = rest
                    .split_once("\">")
                    .filter(|(number, _)| *number == notes.to_string())
                    .and_then(|(_, note)| note.strip_suffix("</text>"))
                    .filter(|note| !note.contains('<'));
                if note.is_none() {
                    return Err(refused(format!(
                        "line {at} is not note {notes} in order, or holds markup"
                    )));
                }
            } else {
                return Err(refused(format!("line {at} is no view, dimension or note")));
            }
        }
        if open {
            return Err(refused("a view is left open".into()));
        }
        if drawn + notes == 0 {
            return Err(refused("it draws nothing".into()));
        }
        Ok(())
    }
}

impl SourceHandler for ReleaseDrawing {
    fn family(&self) -> &'static Family {
        &RELEASE_DRAWING
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        ReleaseDrawing::read(path, bytes)
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { path } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "a release-drawing file resolves as the file itself only".to_owned(),
            });
        };
        ReleaseDrawing::read(path, bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(project.clone(), Vec::new(), Discipline::Release, key.clone())?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match ReleaseDrawing::read("release/*.svg", bytes) {
            Ok(()) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

struct Kicad(&'static Family);

impl Kicad {
    fn root(&self) -> Option<&'static [&'static str]> {
        match self.0.id {
            "kicad-sheet" => Some(&["kicad_sch"]),
            "kicad-board" => Some(&["kicad_pcb"]),
            "kicad-symbol-library" => Some(&["kicad_symbol_lib"]),
            "kicad-footprint" => Some(&["footprint", "module"]),
            "kicad-library-table" => Some(&["sym_lib_table", "fp_lib_table"]),
            _ => None,
        }
    }

    fn newest(&self) -> u32 {
        match self.0.id {
            "kicad-sheet" => kicad::SHEET_VERSION,
            "kicad-board" => kicad::BOARD_VERSION,
            "kicad-footprint" => kicad::FOOTPRINT_VERSION,
            "kicad-symbol-library" => kicad::SYMBOL_VERSION,
            _ => kicad::LIB_TABLE_VERSION,
        }
    }

    fn parse(&self, path: &str, bytes: &[u8]) -> Result<kicad::sexpr::Source, Error> {
        kicad::sexpr::Source::parse(path, bytes).map_err(Error::Package)
    }
}

impl SourceHandler for Kicad {
    fn family(&self) -> &'static Family {
        self.0
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        let Some(roots) = self.root() else {
            serde_json::from_slice::<serde_json::Value>(bytes).map_err(|error| {
                Error::Unsupported {
                    what: path.to_owned(),
                    reason: format!("the KiCad project file is not valid JSON: {error}"),
                }
            })?;
            return Ok(());
        };
        let source = self.parse(path, bytes)?;
        if !roots.contains(&source.kind()) {
            return Err(Error::Unsupported {
                what: path.to_owned(),
                reason: format!(
                    "the root expression is ({}), not one of ({})",
                    source.kind(),
                    roots.join("), (")
                ),
            });
        }
        Ok(())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Electronics,
            key.clone(),
        )?;
        match key {
            ObjectKey::SheetPin {
                sheet_path,
                symbol,
                pin,
            } => {
                let source = self.parse(self.0.id, bytes)?;
                let found = source.by_uuid(&["kicad_sch", "symbol"], symbol).is_some();
                if !found {
                    return Err(Error::Unresolved(object));
                }
                Ok(Resolved {
                    object,
                    revision: None,
                    kind: key.kind(),
                    value: None,
                    links: vec![
                        Link::Missing {
                            relation: "net",
                            reason: format!(
                                "pin {pin} of symbol {symbol} on sheet {sheet_path} has no \
                                 intended net on this sheet"
                            ),
                            editor: "kicad-sheet",
                        },
                        Link::Missing {
                            relation: "contact",
                            reason: "no bench contact is bound to this terminal".to_owned(),
                            editor: "assembly-bindings",
                        },
                    ],
                })
            }
            ObjectKey::BoardPad {
                board: _,
                footprint,
                pad,
            } => {
                let source = self.parse(self.0.id, bytes)?;
                let found = source
                    .by_uuid(&["kicad_pcb", "footprint"], footprint)
                    .is_some();
                if !found {
                    return Err(Error::Unresolved(object));
                }
                Ok(Resolved {
                    object,
                    revision: None,
                    kind: key.kind(),
                    value: None,
                    links: vec![Link::Missing {
                        relation: "terminal",
                        reason: format!("pad {pad} is not yet bound to a sheet terminal"),
                        editor: "assembly-bindings",
                    }],
                })
            }
            ObjectKey::Source { path } => Ok(Resolved {
                object,
                revision: None,
                kind: key.kind(),
                value: Some(Quantity::displayed(
                    bytes.len() as f64,
                    "B",
                    &format!("{} bytes", bytes.len()),
                )),
                links: vec![Link::Missing {
                    relation: "entry",
                    reason: format!("{path} is not the manifest entry of this revision"),
                    editor: "kicad-project",
                }],
            }),
            _ => Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: format!("the {} family resolves no {} key", self.0.id, key.kind()),
            }),
        }
    }

    fn support(&self, bytes: &[u8]) -> Support {
        if self.root().is_none() {
            return match serde_json::from_slice::<serde_json::Value>(bytes) {
                Ok(_) => Support::Writable,
                Err(error) => Support::read_only(format!("the project file is not JSON: {error}")),
            };
        }
        if self.0.id == "kicad-library-table" {
            return match kicad::library_table::LibraryTable::parse(self.0.id, bytes) {
                Ok(table) if table.writable() => Support::Writable,
                Ok(table) => Support::read_only(format!(
                    "table version {} is newer than the {} this codec writes, so the file stays \
                     exactly as it is",
                    table.version(),
                    kicad::LIB_TABLE_VERSION
                )),
                Err(detail) => Support::read_only(detail),
            };
        }
        let source = match kicad::sexpr::Source::parse(self.0.id, bytes) {
            Ok(source) => source,
            Err(detail) => return Support::read_only(detail),
        };
        let declared = source
            .root()
            .child("version")
            .and_then(|node| node.text(1))
            .and_then(|text| text.parse::<u32>().ok());
        let Some(version) = declared else {
            return Support::read_only(
                "the file declares no (version ...), so an edit could change its meaning"
                    .to_owned(),
            );
        };
        match kicad::version_support(self.0.id, source.kind(), version, self.newest()) {
            Ok(true) => Support::Writable,
            Ok(false) => Support::read_only(format!(
                "version {version} is newer than the {} this codec writes, so the file stays \
                 exactly as it is",
                self.newest()
            )),
            Err(detail) => Support::read_only(detail),
        }
    }
}

struct Json(&'static Family, &'static [&'static str]);

pub const EARLIER_LAYOUT_SCHEMA: &str = "ailuros.layout/1";

pub const EARLIER_BINDINGS_SCHEMA: &str = "ailuros.bindings/1";

impl Json {
    fn schema(bytes: &[u8]) -> Option<String> {
        let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        value
            .get("schema")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }
}

fn plate_dimensions(value: &serde_json::Value) -> bool {
    let Some(object) = value.as_object().filter(|o| o.len() == 7) else {
        return false;
    };
    let [Some(width), Some(depth), Some(height), Some(bore), Some(fillet), Some(shell), Some(scale)] =
        ["width", "depth", "height", "bore", "fillet", "shell", "top_scale"].map(|key| {
            object.get(key)?.as_f64().filter(|v| (0.0..=1e5).contains(v))
        })
    else {
        return false;
    };
    let min = 1e-4;
    let side = width.min(depth);
    height >= min && bore >= min && bore + 2.0 * min < side
        && (fillet == 0.0 || fillet >= min && 2.0 * fillet <= side)
        && (shell == 0.0 || shell >= min && shell + min < height && 2.0 * shell + bore + min < side)
        && (0.1..=10.0).contains(&scale)
}

impl SourceHandler for Json {
    fn family(&self) -> &'static Family {
        self.0
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if self.0.id == RETENTION.id && Self::schema(bytes).as_deref() == Some(crate::study::portable::CHOICE) {
            crate::study::portable::validate(path, bytes).map_err(Error::Refused)?;
        }
        if self.0.id == COMPONENT_RECORD.id && Self::schema(bytes).as_deref()==Some(lince_ecad::catalogue::component::SCHEMA){
            lince_ecad::catalogue::component::Record::read(path, bytes)
                .map_err(|why| Error::Refused(format!("{path} · {why}")))?;
        }
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|error| Error::Unsupported {
                what: path.to_owned(),
                reason: format!("not valid JSON: {error}"),
            })?;
        if !value.is_object() {
            return Err(Error::Unsupported {
                what: path.to_owned(),
                reason: "the document is not a JSON object".to_owned(),
            });
        }
        if value.get("schema").is_none() {
            if self.0.id == MECHANICAL_FEATURES.id && plate_dimensions(&value) {
                return Ok(());
            }
            return Err(Error::Unsupported {
                what: path.to_owned(),
                reason: "the document declares no schema, so no reader owns it".to_owned(),
            });
        }
        Ok(())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let discipline = self.0.discipline().unwrap_or(Discipline::Requirements);
        let object = ObjectRef::new(project.clone(), Vec::new(), discipline, key.clone())?;
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|error| Error::Package(error.to_string()))?;
        let named = match key {
            ObjectKey::Experiment { id } | ObjectKey::Dependency { id } => Some(id.as_str()),
            ObjectKey::Contact { hole } => Some(hole.as_str()),
            _ => None,
        };
        if let Some(wanted) = named
            && !mentions(&value, wanted)
        {
            return Err(Error::Unresolved(object));
        }
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match Json::schema(bytes) {
            None if self.0.id == MECHANICAL_FEATURES.id
                && serde_json::from_slice(bytes).is_ok_and(|value| plate_dimensions(&value)) =>
                Support::read_only("Convert the dimensioned plate to a feature history before editing."),
            None => Support::read_only(
                "the document declares no schema, so an edit could change its meaning".to_owned(),
            ),
            Some(declared) if self.1.is_empty() => match declared.rsplit_once('/') {
                Some((_, "1")) => Support::Writable,
                _ => Support::read_only(format!(
                    "schema {declared} is not a version this build writes"
                )),
            },
            Some(declared) if self.1.contains(&declared.as_str()) => Support::Writable,
            Some(declared) => Support::read_only(format!(
                "schema {declared} is not {}, so the file stays exactly as it is",
                self.1.join(" or ")
            )),
        }
    }
}

fn mentions(value: &serde_json::Value, wanted: &str) -> bool {
    match value {
        serde_json::Value::String(text) => text == wanted,
        serde_json::Value::Array(items) => items.iter().any(|item| mentions(item, wanted)),
        serde_json::Value::Object(fields) => fields
            .iter()
            .any(|(key, item)| key == wanted || mentions(item, wanted)),
        _ => false,
    }
}

struct Contacts;

pub const CONTACTS_HEADER: &[&str] = &["part", "pin", "socket"];

impl Contacts {
    fn rows(path: &str, bytes: &[u8]) -> Result<crate::bench::Contacts, Error> {
        crate::bench::Contacts::read(bytes).map_err(|error| Error::Unsupported {
            what: path.to_owned(),
            reason: error.to_string(),
        })
    }
}

impl SourceHandler for Contacts {
    fn family(&self) -> &'static Family {
        &BENCH_CONTACTS
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        Contacts::rows(path, bytes).map(|_| ())
    }

    fn same_content_is_equivalent(&self) -> bool {
        true
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(project.clone(), Vec::new(), Discipline::Bench, key.clone())?;
        let ObjectKey::Contact { hole } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "the contact table resolves contacts only".to_owned(),
            });
        };
        let table = Contacts::rows("bench/contacts.csv", bytes)?;
        if !table.rows().iter().any(|row| &row.socket == hole) {
            return Err(Error::Unresolved(object));
        }
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match self.validate("bench/contacts.csv", bytes) {
            Ok(()) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

pub const MODEL_SELECTIONS_PATH: &str = "assembly/model-selections.json";

pub const MODEL_SELECTIONS_SCHEMA: &str = "ailuros.model-selections/1";

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSelection {
    pub occurrence: String,
    pub variant: String,
    pub interface_revision: String,
    pub model: String,
    pub model_revision: String,
    pub file: String,
    #[serde(default)]
    pub digest: String,
    #[serde(default, deserialize_with = "selection_map")]
    pub ports: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "selection_map")]
    pub overrides: BTreeMap<String, f64>,
}

fn selection_map<'de, T: serde::Deserialize<'de>, D: serde::Deserializer<'de>>(
    reader: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    use serde::de::{Error as _, MapAccess, Visitor};
    struct Entries<T>(std::marker::PhantomData<T>);
    impl<'de, T: serde::Deserialize<'de>> Visitor<'de> for Entries<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unique model input names")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut values = BTreeMap::new();
            while let Some(name) = map.next_key::<String>()? {
                if name.trim().is_empty() || values.contains_key(&name) {
                    return Err(A::Error::custom(format!("Empty or repeated model key {name:?}")));
                }
                values.insert(name, map.next_value()?);
            }
            Ok(values)
        }
    }
    reader.deserialize_map(Entries::<T>(std::marker::PhantomData))
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelSelectionsDocument {
    schema: String,
    selections: Vec<ModelSelection>,
}

pub fn read_model_selections(bytes: &[u8]) -> Result<Vec<ModelSelection>, Error> {
    let document: ModelSelectionsDocument =
        serde_json::from_slice(bytes).map_err(|error| Error::Unsupported {
            what: "assembly/model-selections.json".to_owned(),
            reason: error.to_string(),
        })?;
    if document.schema != MODEL_SELECTIONS_SCHEMA {
        return Err(Error::Unsupported {
            what: "assembly/model-selections.json".to_owned(),
            reason: format!(
                "schema {} is not {MODEL_SELECTIONS_SCHEMA}; the file is preserved and read-only",
                document.schema
            ),
        });
    }
    validate_model_selections(&document.selections)?;
    Ok(document.selections)
}

fn validate_model_selections(selections: &[ModelSelection]) -> Result<(), Error> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for selection in selections {
        for (field, value) in [
            ("occurrence", &selection.occurrence),
            ("variant", &selection.variant),
            ("interface_revision", &selection.interface_revision),
            ("model", &selection.model),
            ("model_revision", &selection.model_revision),
            ("file", &selection.file),
        ] {
            if value.trim().is_empty() {
                return Err(Error::Refused(format!(
                    "a model selection leaves {field} empty; a display name cannot identify a model"
                )));
            }
        }
        let digest = &selection.digest;
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(Error::Refused(format!(
                "occurrence {} pins {} by digest {digest:?}, not 64 lowercase hexadecimal \
                 characters of SHA-256; without the digest the file is not pinned",
                selection.occurrence, selection.file
            )));
        }
        if !seen.insert(selection.occurrence.as_str()) {
            return Err(Error::Refused(format!(
                "occurrence {} selects a model twice; version 1 resolves by occurrence and port \
                 and refuses a conflicting association",
                selection.occurrence
            )));
        }
    }
    Ok(())
}

pub fn write_model_selections(selections: &[ModelSelection]) -> Result<Vec<u8>, Error> {
    validate_model_selections(selections)?;
    let mut selections = selections.to_vec();
    selections.sort_by(|a, b| a.occurrence.cmp(&b.occurrence));
    let document = ModelSelectionsDocument {
        schema: MODEL_SELECTIONS_SCHEMA.to_owned(),
        selections,
    };
    let mut text =
        serde_json::to_string_pretty(&document).map_err(|error| Error::Io(error.to_string()))?;
    text.push('\n');
    Ok(text.into_bytes())
}

struct ModelSelections;

impl SourceHandler for ModelSelections {
    fn family(&self) -> &'static Family {
        &ASSEMBLY_MODEL_SELECTIONS
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        read_model_selections(bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Assembly,
            key.clone(),
        )?;
        let ObjectKey::Port { occurrence, port } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "model selections resolve occurrence ports only".to_owned(),
            });
        };
        let selections = read_model_selections(bytes)?;
        let selection = selections
            .iter()
            .find(|selection| &selection.occurrence == occurrence)
            .ok_or_else(|| Error::Unresolved(object.clone()))?;
        let mut links = Vec::new();
        match selection
            .ports
            .iter()
            .find(|(_, occurrence_port)| *occurrence_port == port)
        {
            Some((model_port, _)) => links.push(Link::To {
                relation: "model-port",
                object: ObjectRef::new(
                    project.clone(),
                    Vec::new(),
                    Discipline::Experiments,
                    ObjectKey::Port {
                        occurrence: selection.model.clone(),
                        port: model_port.clone(),
                    },
                )?,
            }),
            None => links.push(Link::Missing {
                relation: "model-port",
                reason: format!(
                    "the model {} revision {} associates no port with {port}",
                    selection.model, selection.model_revision
                ),
                editor: "assembly-model-selections",
            }),
        }
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links,
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match read_model_selections(bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

struct SceneSource;

impl SourceHandler for SceneSource {
    fn family(&self) -> &'static Family {
        &ASSEMBLY_SCENE
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::scene::read(bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Assembly,
            key.clone(),
        )?;
        let document = crate::scene::read(bytes)?;
        let found = match key {
            ObjectKey::Definition(revision) => document.definitions.contains_key(revision),
            ObjectKey::Placement(slot) => document.placements.contains_key(slot),
            ObjectKey::Unit { serial } => !document.history_of(serial).is_empty(),
            ObjectKey::Source { .. } => true,
            _ => {
                return Err(Error::Unsupported {
                    what: key.kind().to_owned(),
                    reason: "the scene resolves definitions, placements and physical units only"
                        .to_owned(),
                });
            }
        };
        if !found {
            return Err(Error::Unresolved(object));
        }
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match crate::scene::read(bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

struct ConnectorSource;

impl SourceHandler for ConnectorSource {
    fn family(&self) -> &'static Family {
        &ASSEMBLY_CONNECTORS
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::connectors::Connectors::read(bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Assembly,
            key.clone(),
        )?;
        let set = crate::connectors::Connectors::read(bytes)?;
        let found = match key {
            ObjectKey::Source { .. } => true,
            ObjectKey::Definition(design) => {
                !set.of(*design).is_empty()
                    || set.envelope(*design).is_some()
                    || !set.budgets_of(*design).is_empty()
            }
            _ => {
                return Err(Error::Unsupported {
                    what: key.kind().to_owned(),
                    reason: "the connectors file resolves itself and the designs it describes"
                        .to_owned(),
                });
            }
        };
        if !found {
            return Err(Error::Unresolved(object));
        }
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match crate::connectors::Connectors::read(bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

struct BenchDevices;

impl SourceHandler for BenchDevices {
    fn family(&self) -> &'static Family {
        &BENCH_DEVICES
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::bench_devices::read(path, bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(project.clone(), Vec::new(), Discipline::Bench, key.clone())?;
        if !matches!(key, ObjectKey::Source { .. }) {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "the bench device record resolves itself".to_owned(),
            });
        }
        crate::bench_devices::read(crate::bench_devices::PATH, bytes)?;
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match crate::bench_devices::read(crate::bench_devices::PATH, bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

struct FirmwareInstallation;

impl SourceHandler for FirmwareInstallation {
    fn family(&self) -> &'static Family {
        &FIRMWARE_INSTALLATION
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::firmware_records::read_installation(path, bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        firmware_record(project, key, || {
            crate::firmware_records::check_installation(
                crate::firmware_records::INSTALLATION,
                bytes,
            )
            .map(|_| ())
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match crate::firmware_records::check_installation(
            crate::firmware_records::INSTALLATION,
            bytes,
        ) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

struct FirmwareEnrollment;

impl SourceHandler for FirmwareEnrollment {
    fn family(&self) -> &'static Family {
        &FIRMWARE_ENROLLMENT
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::firmware_records::read_enrollment(path, bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        firmware_record(project, key, || {
            crate::firmware_records::check_enrollment(crate::firmware_records::ENROLLMENT, bytes)
                .map(|_| ())
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match crate::firmware_records::check_enrollment(crate::firmware_records::ENROLLMENT, bytes)
        {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

fn firmware_record(
    project: &ProjectId,
    key: &ObjectKey,
    check: impl FnOnce() -> Result<(), Error>,
) -> Result<Resolved, Error> {
    let object = ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Firmware,
        key.clone(),
    )?;
    if !matches!(key, ObjectKey::Source { .. }) {
        return Err(Error::Unsupported {
            what: key.kind().to_owned(),
            reason: "a firmware record resolves itself".to_owned(),
        });
    }
    check()?;
    Ok(Resolved {
        object,
        revision: None,
        kind: key.kind(),
        value: None,
        links: Vec::new(),
    })
}

struct RequirementSet;

impl SourceHandler for RequirementSet {
    fn family(&self) -> &'static Family {
        &REQUIREMENT_SET
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::requirements::Requirements::read(bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Requirements,
            key.clone(),
        )?;
        let set = crate::requirements::Requirements::read(bytes)?;
        let found = match key {
            ObjectKey::Source { .. } => true,
            ObjectKey::Criterion { requirement, .. } => set.get(requirement).is_some(),
            _ => {
                return Err(Error::Unsupported {
                    what: key.kind().to_owned(),
                    reason: "the requirement set resolves itself and its requirements".to_owned(),
                });
            }
        };
        if !found {
            return Err(Error::Unresolved(object));
        }
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match crate::requirements::Requirements::read(bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

struct KeptPart;

impl SourceHandler for KeptPart {
    fn family(&self) -> &'static Family {
        &KEPT_PART
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::parts::pinned(path, bytes)
            .map(|_| ())
            .map_err(|reason| Error::Unsupported {
                what: path.to_owned(),
                reason,
            })
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        kept_resolve(project, bytes, key, |bytes| {
            lince_ecad::catalogue::Fork::reopen(bytes)
                .map(|_| ())
                .or_else(|_| lince_ecad::catalogue::Package::reopen(bytes).map(|_| ()))
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        if lince_ecad::catalogue::Fork::reopen(bytes).is_ok() {
            return Support::Writable;
        }
        match lince_ecad::catalogue::Package::reopen(bytes) {
            Ok(_) => Support::Writable,
            Err(reason) => Support::read_only(format!(
                "neither a fork nor a closure this build reads: {reason}"
            )),
        }
    }
}

struct KeptPartFile;

impl SourceHandler for KeptPartFile {
    fn family(&self) -> &'static Family {
        &KEPT_PART_FILE
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        crate::parts::readable(path, bytes).map_err(|reason| Error::Unsupported {
            what: path.to_owned(),
            reason,
        })
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        kept_resolve(project, bytes, key, |bytes| {
            if crate::parts::recognised(bytes) {
                Ok(())
            } else {
                Err("not VRML, STEP or a SPICE model".to_owned())
            }
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        if crate::parts::recognised(bytes) {
            Support::Writable
        } else {
            Support::read_only("not VRML, STEP or a SPICE model, so it is kept as it arrived")
        }
    }
}

fn kept_resolve(
    project: &ProjectId,
    bytes: &[u8],
    key: &ObjectKey,
    reads: impl Fn(&[u8]) -> Result<(), String>,
) -> Result<Resolved, Error> {
    let object = ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Electronics,
        key.clone(),
    )?;
    let ObjectKey::Source { path } = key else {
        return Err(Error::Unsupported {
            what: key.kind().to_owned(),
            reason: "a kept part's member resolves itself".to_owned(),
        });
    };
    reads(bytes).map_err(|reason| Error::Unsupported {
        what: path.clone(),
        reason,
    })?;
    Ok(Resolved {
        object,
        revision: None,
        kind: key.kind(),
        value: None,
        links: Vec::new(),
    })
}

pub fn discipline_directory(discipline: Discipline) -> &'static str {
    directory(discipline)
}
