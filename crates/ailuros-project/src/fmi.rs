//! The optional FMI 3 provider: an external model as a second opinion, never as a requirement.
//!
//! **Ailuros never needs one.** The divider, the bench and every Commodity study are solved
//! natively. An FMU answers one question — given the power a board dissipates, how hot does its
//! housing get — by letting another team's solver receive a power in watts and return a temperature
//! in kelvin. Every native experiment stays available with no FMI installation at all, which is why
//! [`availability`] reports an absent provider as *unavailable with a native alternative* rather
//! than as a failure, and why the alternative here is a real calculation
//! ([`insulated_body`]) and not a sentence.
//!
//! **Opening a project must never run an FMU.** [`describe`] reads `modelDescription.xml` as data
//! and executes nothing: it loads no library, compiles no source, connects to no device and
//! follows no external reference. The archive can be inspected with the model never instantiated.
//! Running one is a separate, explicitly requested, isolated job ([`plan`], [`JobKind::Fmi`]) over
//! a frozen read set.
//!
//! **The reader is bounded.** [`ReadLimits`] caps the bytes, the nesting depth, the element count
//! and the variable count, and the reader — `quick-xml` for the scanning, this module for the
//! policy — refuses a doctype, a CDATA section, an `xi:include`, an external reference, an entity
//! the XML specification does not predefine, and an oversized document before it reads a single
//! variable. Nothing declared in the document is trusted about its own size.
//!
//! **A mismatch is a refusal, never a coercion.** [`bind`] matches variables to project ports by
//! unit, causality and sign, and reports **both endpoints** of every mismatch ([`Mismatch`]). A
//! voltage mapped to a power input, an output bound where an input is required, a reversed sign
//! convention or a missing required input is refused. Silently converting one would move the
//! experiment without saying so.
//!
//! **Agreement is not reproducibility.** A compiled-only FMU can be runnable and impossible to
//! rebuild. [`comparison`] keeps the native and the external series distinguishable, and
//! [`reproducible`] answers only whether the source travels with it. An exchange check and a
//! numerical check are two independent claims ([`verdicts`]): replaying an inaccurate calculation
//! exactly cannot make it accurate.
//!
//! **Timing is checked, never assumed.** Lince time is integer nanoseconds and FMI time is
//! seconds, converted at the boundary ([`to_fmi_seconds`]). A requested communication point that
//! was not reached is never reported as reached ([`accept_step`]), and an edge that a fixed-step
//! model cannot land on either gets a compatible schedule or a refusal ([`schedule`]) — the edge is
//! never silently moved.
//!
//! **Rollback needs verified state capture.** A process-local state handle is not portable bytes:
//! [`rollback`] separates live rewind, a durable checkpoint and replay-only participation.
//!
//! **Running one is [`stepping`]'s.** [`FmuDomain`] bridges an FMI host's Co-Simulation messages —
//! `lince-worker`'s confined host, behind the [`Host`] transport — to the master's
//! [`lince_kernel::Stepping`], checks every returned time, hands a validated early return to the
//! master's checked path, negotiates state capture before any rollback and persists a replay
//! recipe when no portable checkpoint exists.
//!
//! **An FMU is always a dependency.** [`inventory_item`] puts it in
//! `requirements/dependencies.json` with its origin, revision, digest when available, licence,
//! redistribution status, reason, affected operations and replacement path. Unverified terms stay
//! unknown, which blocks adoption from [`crate::dependencies::Phase::Custom`] onward.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use quick_xml::errors::{Error as XmlError, IllFormedError};
use quick_xml::escape::{EscapeError, resolve_predefined_entity};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use lince_ailuros_package::dependencies::Item;

use crate::jobs::{Budget, JobKind, JobSpec, Plan, Tool};
use crate::objects::{Discipline, ObjectKey, ObjectRef};
use crate::{Error, ProjectId};

pub mod stepping;
pub use stepping::{Capture, FmuDomain, Host, HostError, Offered, Returned, Run};

/// The only FMI major version this adapter reads.
pub const FMI_VERSION: &str = "3";

/// The root element of a well-formed description.
const ROOT: &str = "fmiModelDescription";

/// Attribute value prefixes that would take the reader outside the document.
const EXTERNAL: [&str; 5] = ["file:", "http://", "https://", "ftp:", "//"];

/// The largest difference between two sample times that still counts as the same instant, in
/// seconds. Lince time is integer nanoseconds, so a picosecond is below the clock itself.
pub const TIME_TOLERANCE_S: f64 = 1e-12;

/// What kind of interface the FMU exposes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FmuKind {
    /// Each model advances with its own numerical method while Lince sets communication times.
    /// This is the interface the adapter implements.
    CoSimulation,
    /// Lince would own the integration and event handling of the exposed equations.
    ModelExchange,
    /// A clocked model with independently scheduled partitions, activated by the host scheduler.
    ScheduledExecution,
}

impl FmuKind {
    /// The lowercase id used in the dependency inventory and in reports.
    pub fn id(self) -> &'static str {
        match self {
            FmuKind::CoSimulation => "fmi3-co-simulation",
            FmuKind::ModelExchange => "fmi3-model-exchange",
            FmuKind::ScheduledExecution => "fmi3-scheduled-execution",
        }
    }

    /// The element name this interface is declared under.
    pub fn element(self) -> &'static str {
        match self {
            FmuKind::CoSimulation => "CoSimulation",
            FmuKind::ModelExchange => "ModelExchange",
            FmuKind::ScheduledExecution => "ScheduledExecution",
        }
    }
}

impl fmt::Display for FmuKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// How a variable participates in the exchange.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Causality {
    /// A value set before initialization and held.
    Parameter,
    /// A parameter the model computes from other parameters.
    CalculatedParameter,
    /// A value the host supplies at each communication point.
    Input,
    /// A value the model supplies at each communication point.
    Output,
    /// An internal value, exposed for inspection only.
    Local,
    /// The independent variable: time.
    Independent,
    /// A parameter that changes the model's structure, such as an array size.
    StructuralParameter,
}

impl Causality {
    /// The spelling the description uses.
    pub fn id(self) -> &'static str {
        match self {
            Causality::Parameter => "parameter",
            Causality::CalculatedParameter => "calculatedParameter",
            Causality::Input => "input",
            Causality::Output => "output",
            Causality::Local => "local",
            Causality::Independent => "independent",
            Causality::StructuralParameter => "structuralParameter",
        }
    }

    /// Read a declared causality; `None` for a spelling FMI 3 does not define.
    pub fn from_id(id: &str) -> Option<Causality> {
        [
            Causality::Parameter,
            Causality::CalculatedParameter,
            Causality::Input,
            Causality::Output,
            Causality::Local,
            Causality::Independent,
            Causality::StructuralParameter,
        ]
        .into_iter()
        .find(|causality| causality.id() == id)
    }
}

impl fmt::Display for Causality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// How often a variable may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Variability {
    /// Never changes.
    Constant,
    /// Fixed after initialization.
    Fixed,
    /// Changeable between communication points, not during a step.
    Tunable,
    /// Changes only at events.
    Discrete,
    /// Changes continuously with time.
    Continuous,
}

impl Variability {
    /// The spelling the description uses.
    pub fn id(self) -> &'static str {
        match self {
            Variability::Constant => "constant",
            Variability::Fixed => "fixed",
            Variability::Tunable => "tunable",
            Variability::Discrete => "discrete",
            Variability::Continuous => "continuous",
        }
    }

    /// Read a declared variability; `None` for a spelling FMI 3 does not define.
    pub fn from_id(id: &str) -> Option<Variability> {
        [
            Variability::Constant,
            Variability::Fixed,
            Variability::Tunable,
            Variability::Discrete,
            Variability::Continuous,
        ]
        .into_iter()
        .find(|variability| variability.id() == id)
    }
}

impl fmt::Display for Variability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Which way a positive value flows.
///
/// The description does not state this: FMI declares a unit and a causality and leaves the meaning
/// of the sign to the two teams. So the adapter derives it from the causality — a value the host
/// supplies flows into the model, a value the model supplies flows out — and the binding must agree
/// explicitly. A dissipation that is positive out of the circuit and positive into the thermal body
/// is the same watt counted once; binding the two without saying so counts it twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sign {
    /// Positive means the quantity enters the model.
    IntoModel,
    /// Positive means the quantity leaves the model.
    OutOfModel,
}

impl Sign {
    /// The lowercase id used in mismatch reasons.
    pub fn id(self) -> &'static str {
        match self {
            Sign::IntoModel => "into the model",
            Sign::OutOfModel => "out of the model",
        }
    }
}

impl fmt::Display for Sign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// One exposed variable, with its unit, causality and variability.
#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    /// The variable name, which is its identity in the description.
    pub name: String,
    /// The unit symbol as declared, such as `W` or `K`. Empty when the description declares none.
    pub unit: String,
    /// How it participates in the exchange.
    pub causality: Causality,
    /// How often it may change.
    pub variability: Variability,
    /// The declared start value, when there is one.
    pub start: Option<f64>,
    /// The FMI value reference, unique within one description.
    pub value_reference: u32,
    /// Which way a positive value flows, derived from the causality.
    pub sign: Sign,
}

impl Variable {
    /// Whether the host must supply this variable at every communication point.
    pub fn is_input(&self) -> bool {
        self.causality == Causality::Input
    }

    /// Whether the host must supply a value before the model can start: an input with no declared
    /// start value has nothing to begin from.
    pub fn is_required(&self) -> bool {
        self.is_input() && self.start.is_none()
    }
}

/// The capability flags the description declares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// `canGetAndSetFMUState`: state capture and restoration within this process.
    pub can_get_and_set_state: bool,
    /// `canSerializeFMUState`: the state can be turned into bytes.
    pub can_serialize_state: bool,
    /// `providesDirectionalDerivatives`.
    pub provides_directional_derivatives: bool,
    /// `canHandleVariableCommunicationStepSize`.
    pub can_handle_variable_step: bool,
    /// `hasEventMode`: the model needs event mode, which the first adapter declines.
    pub event_mode: bool,
    /// `providesIntermediateUpdate`: intermediate callbacks, which the first adapter declines.
    pub provides_intermediate_update: bool,
    /// `canReturnEarlyAfterIntermediateUpdate`. An early return itself is accepted through the
    /// master's checked path ([`stepping::FmuDomain`]); the intermediate update that would ask
    /// for one is declined with [`Capabilities::provides_intermediate_update`].
    pub can_return_early: bool,
}

/// What travels with the FMU, and what the worker actually used.
///
/// The description lists neither the binaries nor the platform tuples — those are the archive's
/// layout — so `platforms` and `binary` are filled by the component that opened the archive and ran
/// the model, not by [`describe`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provenance {
    /// The FMI version string the description declares.
    pub fmi_version: String,
    /// `modelIdentifier` of the chosen interface.
    pub model_identifier: String,
    /// `instantiationToken`, which identifies the exact build the description belongs to.
    pub instantiation_token: String,
    /// The package-relative path the FMU travels at, when it travels.
    pub path: Option<String>,
    /// Lowercase hexadecimal SHA-256 of the FMU, when one is available.
    pub sha256: Option<String>,
    /// The platform tuples whose binaries the archive carries.
    pub platforms: Vec<String>,
    /// The binary the worker actually loaded, once it has.
    pub binary: Option<String>,
    /// Whether a compatible runtime has been tested for restoring a serialized checkpoint.
    pub runtime_tested: bool,
}

/// Whether the FMU may be passed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Redistribute {
    /// The terms permit passing it on.
    Permitted,
    /// It may be used here and must not travel in a shared copy.
    NotBundled,
    /// The terms have not been established. Unverified terms stay unknown.
    Unverified,
}

impl Redistribute {
    /// The spelling the dependency inventory records.
    pub fn id(self) -> &'static str {
        match self {
            Redistribute::Permitted => "permitted",
            Redistribute::NotBundled => "not-bundled",
            Redistribute::Unverified => "unverified",
        }
    }
}

impl fmt::Display for Redistribute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// What the dependency inventory must record about the model's terms.
///
/// `source_available` is read from the description: an interface that declares source files can be
/// rebuilt, and one that declares none is compiled only. Nothing else here is inferred — a licence
/// string is evidence to review, so `redistribute` starts [`Redistribute::Unverified`] until a
/// builder records a decision.
#[derive(Clone, Debug, PartialEq)]
pub struct Rights {
    /// The licence or agreement as declared, or `unknown`.
    pub licence: String,
    /// Whether the archive carries source that can rebuild the model.
    pub source_available: bool,
    /// Whether it may be passed on.
    pub redistribute: Redistribute,
    /// Why the declaration stands as recorded.
    pub notes: String,
}

impl Default for Rights {
    fn default() -> Rights {
        Rights {
            licence: "unknown".to_owned(),
            source_available: false,
            redistribute: Redistribute::Unverified,
            notes: "no distribution grant on file".to_owned(),
        }
    }
}

/// What one output directly depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Feedthrough {
    /// The description names exactly these inputs.
    Declared(Vec<String>),
    /// The description says nothing, so every input is assumed to feed through directly. Unknown
    /// direct dependencies are treated conservatively, because an undeclared algebraic loop that
    /// is discovered while running has already changed the experiment.
    Unknown,
}

/// An optional external model.
///
/// Ailuros never needs one: the divider, the bench and every Commodity study are solved natively.
/// An FMU is a second opinion, and a compiled-only FMU can be runnable yet impossible to rebuild.
#[derive(Clone, Debug, PartialEq)]
pub struct Fmu {
    /// `modelName`: the model's identity in the description.
    pub id: String,
    /// The pinned version, or the instantiation token when the description declares no version.
    pub revision: String,
    /// Which interface this adapter will use.
    pub kind: FmuKind,
    /// Every exposed scalar Float64 variable, in declaration order.
    pub interface: Vec<Variable>,
    /// The declared capability flags.
    pub capabilities: Capabilities,
    /// What travels with it, and what actually ran.
    pub provenance: Provenance,
    /// What the dependency inventory must record about it.
    pub rights: Rights,
    /// Direct feedthrough per output name, conservative when the description does not say.
    pub dependencies: BTreeMap<String, Feedthrough>,
    /// Features this adapter declines, reported before anything runs.
    pub unsupported: Vec<String>,
}

impl Fmu {
    /// The variables the host must supply at every communication point, in name order.
    pub fn inputs(&self) -> Vec<&Variable> {
        let mut inputs: Vec<&Variable> = self
            .interface
            .iter()
            .filter(|variable| variable.is_input())
            .collect();
        inputs.sort_by(|a, b| a.name.cmp(&b.name));
        inputs
    }

    /// The variables the model supplies, in name order.
    pub fn outputs(&self) -> Vec<&Variable> {
        let mut outputs: Vec<&Variable> = self
            .interface
            .iter()
            .filter(|variable| variable.causality == Causality::Output)
            .collect();
        outputs.sort_by(|a, b| a.name.cmp(&b.name));
        outputs
    }

    /// One variable by name.
    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.interface
            .iter()
            .find(|variable| variable.name == name)
    }

    /// Whether this adapter can run the model at all, given the features it declines.
    pub fn runnable(&self) -> bool {
        self.unsupported.is_empty()
    }
}

/// How far the model may participate in rollback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rollback {
    /// State capture and restoration work in this process, so a peer that advanced too far can be
    /// rewound to an agreed earlier boundary. The handle is process local and is not portable
    /// bytes.
    Live,
    /// The state can also be serialized and a compatible runtime has been tested, so a checkpoint
    /// survives the process.
    Durable,
    /// Neither: the model may run separately on recorded inputs, and a replay recipe is persisted
    /// instead of a checkpoint. It cannot promise live rewind or transactional replay.
    ReplayOnly {
        /// Which flag or test is missing.
        reason: String,
    },
}

/// What rollback this model can take part in.
pub fn rollback(fmu: &Fmu) -> Rollback {
    if !fmu.capabilities.can_get_and_set_state {
        return Rollback::ReplayOnly {
            reason: "the description does not declare canGetAndSetFMUState".to_owned(),
        };
    }
    if !fmu.capabilities.can_serialize_state {
        return Rollback::Live;
    }
    if !fmu.provenance.runtime_tested {
        return Rollback::Live;
    }
    Rollback::Durable
}

/// The bounds [`describe`] applies to one `modelDescription.xml`.
///
/// Nothing declared inside the document is trusted about its own size: the reader counts what it
/// actually walks and compares those counts with these numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLimits {
    /// The most bytes the document may occupy.
    pub max_bytes: usize,
    /// The deepest element nesting admitted.
    pub max_depth: usize,
    /// The most elements admitted, of any name.
    pub max_elements: usize,
    /// The most variable elements admitted under `ModelVariables`.
    pub max_variables: usize,
}

impl ReadLimits {
    /// 1 MiB, 32 levels deep, 20 000 elements and 2048 variables: what an interactive inspection
    /// opens by hand. A reference `modelDescription.xml` is a few kilobytes; a test builds its own
    /// small bounds with [`ReadLimits::new`] and checks behaviour exactly at and one beyond each.
    pub const DEFAULT: ReadLimits = ReadLimits {
        max_bytes: 1024 * 1024,
        max_depth: 32,
        max_elements: 20_000,
        max_variables: 2048,
    };

    /// Build injected bounds.
    pub const fn new(
        max_bytes: usize,
        max_depth: usize,
        max_elements: usize,
        max_variables: usize,
    ) -> ReadLimits {
        ReadLimits {
            max_bytes,
            max_depth,
            max_elements,
            max_variables,
        }
    }
}

impl Default for ReadLimits {
    fn default() -> ReadLimits {
        ReadLimits::DEFAULT
    }
}

/// One element the bounded reader walked, with the path it sits at.
#[derive(Clone, Debug, PartialEq)]
struct Node {
    /// The ancestor element names, outermost first, excluding this one.
    path: Vec<String>,
    /// The index of this element's parent in the walked list; `None` for the root.
    parent: Option<usize>,
    /// This element's name.
    name: String,
    /// Its attributes, by name.
    attributes: BTreeMap<String, String>,
}

impl Node {
    /// One attribute, trimmed; `None` when it is absent.
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(|value| value.trim())
    }

    /// A declared boolean attribute, `false` when absent, as FMI defaults every capability flag.
    fn flag(&self, name: &str) -> bool {
        matches!(self.attribute(name), Some("true") | Some("1"))
    }

    /// Whether this element's direct parent is `name`.
    fn under(&self, name: &str) -> bool {
        self.path.last().map(String::as_str) == Some(name)
    }
}

/// Whether the element at `index` has a direct child named `name`.
fn has_child(nodes: &[Node], index: usize, name: &str) -> bool {
    nodes
        .iter()
        .any(|node| node.parent == Some(index) && node.name == name)
}

/// Whether the element at `index` has a grandchild named `name` under a child named `through`.
fn has_grandchild(nodes: &[Node], index: usize, through: &str, name: &str) -> bool {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.parent == Some(index) && node.name == through)
        .any(|(child, _)| has_child(nodes, child, name))
}

/// The most entries an `.fmu` archive may list before [`read_fmu`] reads anything from it.
pub const MAX_ARCHIVE_ENTRIES: usize = 4096;

/// Read an `.fmu` archive's metadata, executing nothing: the bounded metadata reader the inspection
/// before running uses (FMI, "Add a bounded metadata reader to the project adapter").
///
/// Refuses an archive that is not a ZIP, lists more than [`MAX_ARCHIVE_ENTRIES`] entries or the
/// same name twice, or carries no `modelDescription.xml`; and a description declared or found,
/// while inflating, larger than `limits.max_bytes` — the bytes are counted as they come, so a
/// stated size is never trusted. The description is then read by [`describe`] under the same
/// `limits`. Only names are read from the rest of the archive: the platforms whose binary for the
/// model identifier it carries become [`Provenance::platforms`], and the archive's SHA-256
/// becomes [`Provenance::sha256`]. No binary is opened here; running one is the worker's.
pub fn read_fmu(archive: &[u8], limits: ReadLimits) -> Result<Fmu, Error> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive))
        .map_err(|e| Error::Refused(format!("the FMU is not a readable archive: {e}")))?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(Error::Refused(format!(
            "the FMU lists {} entries and at most {MAX_ARCHIVE_ENTRIES} are admitted",
            zip.len()
        )));
    }
    if zip.has_duplicate_names() {
        return Err(Error::Refused(
            "the FMU lists one name twice, so which entry is meant is ambiguous".to_owned(),
        ));
    }
    let mut names = Vec::with_capacity(zip.len());
    for name in zip.file_names() {
        let name = name.map_err(|e| Error::Refused(format!("an FMU entry's name: {e}")))?;
        names.push(name.into_owned());
    }
    let description = {
        let entry = zip.by_name("modelDescription.xml").map_err(|_| {
            Error::Refused("the FMU carries no modelDescription.xml".to_owned())
        })?;
        let declared = entry.size();
        let bound = limits.max_bytes as u64;
        if declared > bound {
            return Err(Error::Refused(format!(
                "the model description is {declared} bytes and at most {bound} are admitted"
            )));
        }
        let mut bytes = Vec::new();
        entry
            .take(bound.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| Error::Refused(format!("the model description could not be read: {e}")))?;
        if bytes.len() > limits.max_bytes {
            return Err(Error::Refused(format!(
                "the model description inflates past {bound} bytes, more than it declares"
            )));
        }
        bytes
    };
    let mut fmu = describe(&description, limits)?;
    let identifier = fmu.provenance.model_identifier.clone();
    let platforms: BTreeSet<String> = names
        .iter()
        .filter_map(|name| {
            let (platform, file) = name.strip_prefix("binaries/")?.split_once('/')?;
            let (stem, extension) = file.rsplit_once('.')?;
            (stem == identifier
                && matches!(extension, "so" | "dll" | "dylib")
                && !platform.is_empty())
            .then(|| platform.to_owned())
        })
        .collect();
    fmu.provenance.platforms = platforms.into_iter().collect();
    fmu.provenance.sha256 = Some(crate::session::sha256_hex(archive));
    Ok(fmu)
}

/// Read one `modelDescription.xml` as data, executing nothing.
///
/// Refuses, before reading any variable: an oversized document, invalid UTF-8, a doctype, an
/// entity reference other than a character reference or one of the five XML predefines, a CDATA
/// section, a mismatched close tag, an `xi:include`, an
/// attribute pointing outside the document, nesting past `limits.max_depth`, more elements than
/// `limits.max_elements` and more variables than `limits.max_variables`. Then it checks the model
/// identity, the interface, the value references, the types, the units, the causalities, the
/// direct dependencies and the capability flags, and reports the features this adapter declines in
/// [`Fmu::unsupported`] rather than discovering them while running.
pub fn describe(model_description_xml: &[u8], limits: ReadLimits) -> Result<Fmu, Error> {
    if model_description_xml.len() > limits.max_bytes {
        return Err(Error::Refused(format!(
            "the model description is {} bytes and at most {} are admitted",
            model_description_xml.len(),
            limits.max_bytes
        )));
    }
    let text = std::str::from_utf8(model_description_xml)
        .map_err(|error| Error::Refused(format!("the model description is not UTF-8: {error}")))?;
    let nodes = parse(text, &limits)?;
    let root = nodes
        .first()
        .filter(|node| node.path.is_empty() && node.name == ROOT)
        .ok_or_else(|| {
            Error::Refused(format!(
                "the model description does not start with a <{ROOT}> element"
            ))
        })?;
    let fmi_version = root.attribute("fmiVersion").unwrap_or_default().to_owned();
    if !fmi_version.starts_with(FMI_VERSION) {
        return Err(Error::Unsupported {
            what: format!("FMI {fmi_version}"),
            reason: format!("this adapter reads FMI {FMI_VERSION} descriptions only"),
        });
    }
    let id = non_empty(root.attribute("modelName"), "modelName")?;
    let instantiation_token = root
        .attribute("instantiationToken")
        .unwrap_or_default()
        .to_owned();
    let revision = match root.attribute("version") {
        Some(version) if !version.is_empty() => version.to_owned(),
        _ if !instantiation_token.is_empty() => instantiation_token.clone(),
        _ => {
            return Err(Error::Refused(format!(
                "{id} declares neither a version nor an instantiation token, so the revision it \
                 would be pinned at is unknown"
            )));
        }
    };

    let mut unsupported = Vec::new();
    let (kind, chosen) = choose_interface(&nodes, &id, &mut unsupported)?;
    let interface = &nodes[chosen];
    let capabilities = Capabilities {
        can_get_and_set_state: interface.flag("canGetAndSetFMUState"),
        can_serialize_state: interface.flag("canSerializeFMUState"),
        provides_directional_derivatives: interface.flag("providesDirectionalDerivatives"),
        can_handle_variable_step: interface.flag("canHandleVariableCommunicationStepSize"),
        event_mode: interface.flag("hasEventMode"),
        provides_intermediate_update: interface.flag("providesIntermediateUpdate"),
        can_return_early: interface.flag("canReturnEarlyAfterIntermediateUpdate"),
    };
    if capabilities.event_mode {
        unsupported.push(
            "the model requires event mode, which the first adapter declines".to_owned(),
        );
    }
    if capabilities.provides_intermediate_update {
        unsupported.push(
            "the model requires intermediate callbacks, which the first adapter declines"
                .to_owned(),
        );
    }
    // An early return is accepted: the master's checked path rolls the peers back to the
    // model's last successful time and processes its event there once
    // (`lince_kernel::master::SettleError::Early`, `stepping::FmuDomain`).
    let model_identifier = non_empty(interface.attribute("modelIdentifier"), "modelIdentifier")?;
    // A rebuildable model declares source files under the interface it is built for. An archive
    // that declares none is compiled only, whatever its licence says.
    let source_available = has_grandchild(&nodes, chosen, "SourceFiles", "File");
    let licence = match root.attribute("license") {
        Some(license) if !license.is_empty() => license.to_owned(),
        _ => "unknown".to_owned(),
    };

    let (interface_variables, by_reference) = read_variables(&nodes, &limits, &mut unsupported)?;
    let dependencies = read_dependencies(&nodes, &interface_variables, &by_reference);

    Ok(Fmu {
        id,
        revision,
        kind,
        interface: interface_variables,
        capabilities,
        provenance: Provenance {
            fmi_version,
            model_identifier,
            instantiation_token,
            path: None,
            sha256: None,
            platforms: Vec::new(),
            binary: None,
            runtime_tested: false,
        },
        rights: Rights {
            licence,
            source_available,
            redistribute: Redistribute::Unverified,
            notes: if source_available {
                "the archive declares source files; the terms still need review".to_owned()
            } else {
                "the archive declares no source files, so the model is compiled only".to_owned()
            },
        },
        dependencies,
        unsupported,
    })
}

/// A required attribute that is present and not blank.
fn non_empty(value: Option<&str>, name: &str) -> Result<String, Error> {
    match value {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => Err(Error::Refused(format!(
            "the model description declares no {name}"
        ))),
    }
}

/// The interface this adapter will use, preferring Co-Simulation, by its index in the walked list.
fn choose_interface(
    nodes: &[Node],
    id: &str,
    unsupported: &mut Vec<String>,
) -> Result<(FmuKind, usize), Error> {
    let order = [
        FmuKind::CoSimulation,
        FmuKind::ModelExchange,
        FmuKind::ScheduledExecution,
    ];
    for kind in order {
        if let Some((index, _)) = nodes
            .iter()
            .enumerate()
            .find(|(_, node)| node.name == kind.element() && node.under(ROOT))
        {
            if kind == FmuKind::ModelExchange {
                unsupported.push(
                    "Model Exchange would make Lince own the integration and event handling of the \
                     exposed equations"
                        .to_owned(),
                );
            }
            if kind == FmuKind::ScheduledExecution {
                unsupported.push(
                    "Scheduled Execution needs the host scheduler to activate the right partitions \
                     in the right order"
                        .to_owned(),
                );
            }
            return Ok((kind, index));
        }
    }
    Err(Error::Refused(format!(
        "{id} declares no CoSimulation, ModelExchange or ScheduledExecution interface"
    )))
}

/// Read the scalar Float64 variables, refusing a duplicate value reference and counting every
/// variable element against the bound.
fn read_variables(
    nodes: &[Node],
    limits: &ReadLimits,
    unsupported: &mut Vec<String>,
) -> Result<(Vec<Variable>, BTreeMap<u32, String>), Error> {
    let declared: Vec<(usize, &Node)> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.under("ModelVariables"))
        .collect();
    if declared.len() > limits.max_variables {
        return Err(Error::Refused(format!(
            "the model description declares {} variables and at most {} are admitted",
            declared.len(),
            limits.max_variables
        )));
    }
    let mut variables = Vec::new();
    let mut by_reference: BTreeMap<u32, String> = BTreeMap::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (index, node) in declared {
        let name = non_empty(node.attribute("name"), "variable name")?;
        if !seen.insert(name.clone()) {
            return Err(Error::Refused(format!(
                "the model description declares the variable {name} twice"
            )));
        }
        let reference = node
            .attribute("valueReference")
            .and_then(|value| value.parse::<u32>().ok())
            .ok_or_else(|| {
                Error::Refused(format!("the variable {name} declares no valueReference"))
            })?;
        if let Some(other) = by_reference.insert(reference, name.clone()) {
            return Err(Error::Refused(format!(
                "the variables {other} and {name} share value reference {reference}"
            )));
        }
        if node.name != "Float64" {
            unsupported.push(format!(
                "the variable {name} is a {} and this adapter begins with scalar Float64 ports",
                node.name
            ));
            continue;
        }
        if has_child(nodes, index, "Dimension") {
            unsupported.push(format!(
                "the variable {name} is an array and this adapter begins with scalar ports"
            ));
            continue;
        }
        let causality = match node.attribute("causality") {
            None => Causality::Local,
            Some(declared) => Causality::from_id(declared).ok_or_else(|| {
                Error::Refused(format!(
                    "the variable {name} declares the causality {declared}, which FMI 3 does not \
                     define"
                ))
            })?,
        };
        let variability = match node.attribute("variability") {
            None => Variability::Continuous,
            Some(declared) => Variability::from_id(declared).ok_or_else(|| {
                Error::Refused(format!(
                    "the variable {name} declares the variability {declared}, which FMI 3 does not \
                     define"
                ))
            })?,
        };
        let start = match node.attribute("start") {
            None => None,
            Some(declared) => Some(declared.parse::<f64>().map_err(|_| {
                Error::Refused(format!(
                    "the start value {declared} of {name} is not a number"
                ))
            })?),
        };
        let sign = match causality {
            Causality::Output | Causality::CalculatedParameter | Causality::Local => {
                Sign::OutOfModel
            }
            _ => Sign::IntoModel,
        };
        variables.push(Variable {
            name,
            unit: node.attribute("unit").unwrap_or_default().to_owned(),
            causality,
            variability,
            start,
            value_reference: reference,
            sign,
        });
    }
    Ok((variables, by_reference))
}

/// Read the declared direct dependencies of each output, conservatively where none are declared.
fn read_dependencies(
    nodes: &[Node],
    variables: &[Variable],
    by_reference: &BTreeMap<u32, String>,
) -> BTreeMap<String, Feedthrough> {
    let mut dependencies = BTreeMap::new();
    for variable in variables {
        if variable.causality == Causality::Output {
            dependencies.insert(variable.name.clone(), Feedthrough::Unknown);
        }
    }
    for node in nodes {
        if node.name != "Output" || !node.under("ModelStructure") {
            continue;
        }
        let Some(name) = node
            .attribute("valueReference")
            .and_then(|value| value.parse::<u32>().ok())
            .and_then(|reference| by_reference.get(&reference))
        else {
            continue;
        };
        let declared = match node.attribute("dependencies") {
            // No attribute at all: the description says nothing, so every input feeds through.
            None => Feedthrough::Unknown,
            Some(list) => Feedthrough::Declared(
                list.split_whitespace()
                    .filter_map(|value| value.parse::<u32>().ok())
                    .filter_map(|reference| by_reference.get(&reference).cloned())
                    .collect(),
            ),
        };
        dependencies.insert(name.clone(), declared);
    }
    dependencies
}

/// Walk the document with `quick-xml`, applying every bound and refusing every construct that
/// could reach outside it.
///
/// Character references and the five predefined entities resolve, so `&amp;` in a description
/// reads as the `&` it stands for. Every other named entity is refused by name: a silently empty
/// expansion would read as a missing field. A doctype is refused outright whatever it declares —
/// `quick-xml` expands no external entity, but a DTD is still a declaration this reader has no
/// business honouring.
fn parse(text: &str, limits: &ReadLimits) -> Result<Vec<Node>, Error> {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    // A mismatched close is an error, never silence; an empty element stays one event; a lone
    // `&` is ill-formed rather than literal text.
    config.check_end_names = true;
    config.allow_unmatched_ends = false;
    config.expand_empty_elements = false;
    config.allow_dangling_amp = false;

    let mut nodes: Vec<Node> = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut parents: Vec<usize> = Vec::new();
    loop {
        match reader.read_event().map_err(refusal)? {
            Event::Eof => break,
            Event::DocType(_) => {
                return Err(Error::Refused(
                    "the model description has a doctype or entity declaration, which this reader \
                     refuses outright"
                        .to_owned(),
                ));
            }
            Event::CData(_) => {
                return Err(Error::Refused(
                    "the model description has a CDATA section, which this reader does not admit"
                        .to_owned(),
                ));
            }
            Event::GeneralRef(reference) => {
                resolve(&reference)?;
            }
            Event::Start(start) => {
                let index = open(&mut nodes, &stack, &parents, &start, limits)?;
                stack.push(nodes[index].name.clone());
                parents.push(index);
            }
            Event::Empty(start) => {
                open(&mut nodes, &stack, &parents, &start, limits)?;
            }
            Event::End(_) => {
                // `check_end_names` already proved this closes the element that is open.
                stack.pop();
                parents.pop();
            }
            Event::Text(_) | Event::Comment(_) | Event::Decl(_) | Event::PI(_) => (),
        }
    }
    if let Some(open) = stack.last() {
        return Err(Error::Refused(format!(
            "the model description never closes <{open}>"
        )));
    }
    Ok(nodes)
}

/// Record one opened element, after the refusals that must happen before it is admitted: an
/// inclusion, an attribute pointing outside the document, and the element and depth bounds.
fn open(
    nodes: &mut Vec<Node>,
    stack: &[String],
    parents: &[usize],
    start: &BytesStart<'_>,
    limits: &ReadLimits,
) -> Result<usize, Error> {
    let name = start.name().0.to_owned();
    if name.is_empty() {
        return Err(Error::Refused(
            "the model description has an element with no name".to_owned(),
        ));
    }
    if name.starts_with("xi:") || name == "include" {
        return Err(Error::Refused(format!(
            "the model description has an <{name}> element, which would pull in an external \
             document"
        )));
    }
    let attributes = read_tag(&name, start)?;
    for (attribute, value) in &attributes {
        let lowered = value.trim().to_ascii_lowercase();
        if EXTERNAL.iter().any(|prefix| lowered.starts_with(prefix)) {
            return Err(Error::Refused(format!(
                "the {attribute} of <{name}> points outside the document at {value}"
            )));
        }
    }
    if nodes.len() >= limits.max_elements {
        return Err(Error::Refused(format!(
            "the model description has more than {} elements",
            limits.max_elements
        )));
    }
    if stack.len() >= limits.max_depth {
        return Err(Error::Refused(format!(
            "the model description nests deeper than {} levels at <{name}>",
            limits.max_depth
        )));
    }
    let index = nodes.len();
    nodes.push(Node {
        path: stack.to_vec(),
        parent: parents.last().copied(),
        name,
        attributes,
    });
    Ok(index)
}

/// The attributes of one start tag, unescaped. A name declared twice is refused: the last value
/// never silently wins.
fn read_tag(name: &str, start: &BytesStart<'_>) -> Result<BTreeMap<String, String>, Error> {
    let mut attributes = BTreeMap::new();
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|why| {
            Error::Refused(format!(
                "the model description has a malformed attribute on <{name}>: {why}"
            ))
        })?;
        let key = attribute.key.as_ref().to_owned();
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(refusal)?;
        if attributes.insert(key.clone(), value.into_owned()).is_some() {
            return Err(Error::Refused(format!(
                "<{name}> declares the attribute {key} twice"
            )));
        }
    }
    Ok(attributes)
}

/// One reference in text: a character reference or one of the five XML predefines, resolved; any
/// other entity is refused by the name it was written with.
fn resolve(reference: &BytesRef<'_>) -> Result<String, Error> {
    if let Some(character) = reference.resolve_char_ref().map_err(refusal)? {
        return Ok(character.to_string());
    }
    let name: &str = reference;
    resolve_predefined_entity(name)
        .map(str::to_owned)
        .ok_or_else(|| Error::Refused(unknown_entity(name)))
}

/// The wording an entity this reader does not define is refused with, wherever it appeared.
fn unknown_entity(name: &str) -> String {
    format!(
        "the model description has the entity reference &{name};, which this reader refuses \
         outright"
    )
}

/// A `quick-xml` failure in this reader's own words, keeping the wording each refusal already had.
fn refusal(error: XmlError) -> Error {
    Error::Refused(match error {
        XmlError::Escape(EscapeError::UnrecognizedEntity(_, name)) => unknown_entity(&name),
        XmlError::Escape(EscapeError::UnterminatedEntity(_)) => {
            "the model description has an unterminated reference".to_owned()
        }
        XmlError::Escape(other) => format!("the model description has a bad reference: {other}"),
        XmlError::IllFormed(IllFormedError::UnclosedReference) => {
            "the model description has an unterminated reference".to_owned()
        }
        XmlError::IllFormed(IllFormedError::MismatchedEndTag { expected, found }) => {
            format!("the model description closes {found} while {expected} is open")
        }
        XmlError::IllFormed(IllFormedError::UnmatchedEndTag(name)) => {
            format!("the model description closes {name} with nothing open")
        }
        XmlError::IllFormed(IllFormedError::MissingEndTag(name)) => {
            format!("the model description never closes <{name}>")
        }
        other => format!("the model description is malformed: {other}"),
    })
}

/// One project port a variable may bind to, with the unit, causality and sign it declares.
///
/// The unit is declared, never inferred from the port's name: a label cannot carry a unit any more
/// than it can carry an identity.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    /// The durable reference to the project port.
    pub object: ObjectRef,
    /// The unit symbol the port carries, such as `W` or `K`.
    pub unit: String,
    /// Which way the exchange runs at this port, from the model's side.
    pub causality: Causality,
    /// Which way a positive value flows, from the model's side.
    pub sign: Sign,
}

/// One refused pairing, with both of its endpoints.
#[derive(Clone, Debug, PartialEq)]
pub struct Mismatch {
    /// The FMU variable.
    pub variable: String,
    /// The project port.
    pub port: ObjectRef,
    /// Why the two cannot be bound, naming both sides.
    pub reason: String,
}

/// One accepted binding of an FMU's variables to project ports.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    /// The FMU this binds.
    pub fmu: String,
    /// The revision it was bound at.
    pub revision: String,
    /// Variable name to project port.
    pub ports: BTreeMap<String, ObjectRef>,
    /// The bound inputs, in name order.
    pub inputs: Vec<String>,
    /// The bound outputs, in name order.
    pub outputs: Vec<String>,
    /// The declared start values the run initializes with.
    pub starts: BTreeMap<String, f64>,
    /// The frozen read set: source path to digest.
    pub read: BTreeMap<String, String>,
    /// The communication points, in milliseconds from the time origin.
    pub schedule_ms: Vec<u64>,
    /// The time origin, in nanoseconds on the Lince clock.
    pub origin_ns: i128,
}

impl Binding {
    /// The same binding over this communication schedule.
    pub fn with_schedule(mut self, schedule_ms: &[u64]) -> Binding {
        self.schedule_ms = schedule_ms.to_vec();
        self
    }

    /// The same binding at this time origin, in nanoseconds on the Lince clock.
    pub fn at_origin(mut self, origin_ns: i128) -> Binding {
        self.origin_ns = origin_ns;
        self
    }
}

/// Bind an FMU's variables to project ports by unit, causality and sign.
///
/// Refuses, reporting **both endpoints** of each mismatch: a variable the description does not
/// declare, a unit that differs from the port's, a causality that differs from the port's, a sign
/// convention that differs from the port's, and a required input — an input with no declared start
/// value — that no port supplies. None of those is coerced: converting a voltage into a power
/// input, or flipping a sign to make a balance close, changes the experiment without saying so.
pub fn bind(fmu: &Fmu, ports: &BTreeMap<String, Port>) -> Result<Binding, Vec<Mismatch>> {
    let mut mismatches = Vec::new();
    let mut bound: BTreeMap<String, ObjectRef> = BTreeMap::new();
    for (name, port) in ports {
        let Some(variable) = fmu.variable(name) else {
            mismatches.push(Mismatch {
                variable: name.clone(),
                port: port.object.clone(),
                reason: format!(
                    "{} declares no variable {name}, so {} has nothing to bind to",
                    fmu.id, port.object
                ),
            });
            continue;
        };
        if variable.unit != port.unit {
            mismatches.push(Mismatch {
                variable: name.clone(),
                port: port.object.clone(),
                reason: format!(
                    "the variable {name} is in {} and the port {} is in {}; a unit is never \
                     coerced",
                    unit_or_none(&variable.unit),
                    port.object,
                    unit_or_none(&port.unit)
                ),
            });
            continue;
        }
        if variable.causality != port.causality {
            mismatches.push(Mismatch {
                variable: name.clone(),
                port: port.object.clone(),
                reason: format!(
                    "the variable {name} is an {} and the port {} is an {}",
                    variable.causality, port.object, port.causality
                ),
            });
            continue;
        }
        if variable.sign != port.sign {
            mismatches.push(Mismatch {
                variable: name.clone(),
                port: port.object.clone(),
                reason: format!(
                    "a positive {name} flows {} and a positive value at the port {} flows {}; the \
                     same watt would be counted twice",
                    variable.sign, port.object, port.sign
                ),
            });
            continue;
        }
        bound.insert(name.clone(), port.object.clone());
    }
    for variable in fmu.inputs() {
        if variable.is_required() && !bound.contains_key(&variable.name) {
            mismatches.push(Mismatch {
                variable: variable.name.clone(),
                port: ports
                    .get(&variable.name)
                    .or_else(|| ports.values().next())
                    .map_or_else(|| model_object(fmu), |port| port.object.clone()),
                reason: format!(
                    "{} requires the input {} in {} and no port supplies it; it declares no start \
                     value to begin from",
                    fmu.id,
                    variable.name,
                    unit_or_none(&variable.unit)
                ),
            });
        }
    }
    if !mismatches.is_empty() {
        mismatches.sort_by(|a, b| a.variable.cmp(&b.variable));
        return Err(mismatches);
    }
    let mut read = BTreeMap::new();
    if let (Some(path), Some(sha256)) = (&fmu.provenance.path, &fmu.provenance.sha256) {
        read.insert(path.clone(), sha256.clone());
    }
    let inputs = fmu
        .inputs()
        .iter()
        .map(|variable| variable.name.clone())
        .filter(|name| bound.contains_key(name))
        .collect();
    let outputs = fmu
        .outputs()
        .iter()
        .map(|variable| variable.name.clone())
        .filter(|name| bound.contains_key(name))
        .collect();
    let starts = fmu
        .interface
        .iter()
        .filter_map(|variable| variable.start.map(|start| (variable.name.clone(), start)))
        .collect();
    Ok(Binding {
        fmu: fmu.id.clone(),
        revision: fmu.revision.clone(),
        ports: bound,
        inputs,
        outputs,
        starts,
        read,
        schedule_ms: Vec::new(),
        origin_ns: 0,
    })
}

/// The model itself as a reference, for the one mismatch that has no project endpoint.
///
/// A required input nobody bound has no second endpoint to name, so the mismatch names the model
/// instead. This is the experiment the binding belongs to, never a project port.
fn model_object(fmu: &Fmu) -> ObjectRef {
    ObjectRef {
        project: ProjectId(fmu.id.clone()),
        occurrence: Vec::new(),
        discipline: Discipline::Experiments,
        key: ObjectKey::Experiment {
            id: fmu.id.clone(),
        },
    }
}

/// A unit symbol as a reason reads it.
fn unit_or_none(unit: &str) -> String {
    if unit.is_empty() {
        "no declared unit".to_owned()
    } else {
        unit.to_owned()
    }
}

/// Describe the isolated job that would run this binding, over a frozen read set.
///
/// The provider runs only as an explicitly requested job: this builds the spec and starts nothing.
/// The settings carry what the experiment must keep with its result — the digest, the port map, the
/// start values, the time origin and the communication schedule — so the run can be repeated with
/// the correct digest and compared within its declared tolerance.
pub fn plan(fmu: &Fmu, binding: &Binding) -> JobSpec {
    let settings = serde_json::json!({
        "schema": "ailuros.fmi/1",
        "model": fmu.id,
        "revision": fmu.revision,
        "interface": fmu.kind.id(),
        "fmi_version": fmu.provenance.fmi_version,
        "model_identifier": fmu.provenance.model_identifier,
        "instantiation_token": fmu.provenance.instantiation_token,
        "sha256": fmu.provenance.sha256,
        "ports": binding
            .ports
            .iter()
            .map(|(name, object)| (name.clone(), object.to_string()))
            .collect::<BTreeMap<String, String>>(),
        "inputs": binding.inputs,
        "outputs": binding.outputs,
        "start_values": binding.starts,
        "origin_ns": binding.origin_ns.to_string(),
        "communication_ms": binding.schedule_ms,
        "can_handle_variable_step": fmu.capabilities.can_handle_variable_step,
        "rollback": match rollback(fmu) {
            Rollback::Durable => "durable",
            Rollback::Live => "live",
            Rollback::ReplayOnly { .. } => "replay-only",
        },
        "unsupported": fmu.unsupported,
    });
    JobSpec {
        kind: JobKind::Fmi,
        read: binding.read.clone(),
        settings,
        expect: JobKind::Fmi.outputs().to_vec(),
        limits: Budget::for_kind(JobKind::Fmi),
    }
}

/// What the interface shows before anything starts, including why it cannot start.
///
/// A plan whose `unavailable` list is non-empty is never dispatchable, which is how an absent FMI
/// installation stays a missing capability instead of a failed run.
pub fn job_plan(fmu: &Fmu, binding: &Binding, provider: Option<&Tool>) -> Plan {
    let spec = plan(fmu, binding);
    let unavailable = match availability(fmu, provider) {
        Availability::Available { .. } => Vec::new(),
        Availability::Unavailable { reason, .. } => vec![reason],
    };
    Plan {
        kind: JobKind::Fmi,
        model: format!("{} ({})", fmu.id, fmu.kind),
        inputs: spec.read.keys().cloned().collect(),
        tool: provider.cloned(),
        outputs: spec.expect.clone(),
        limits: spec.limits,
        unavailable,
    }
}

/// Whether the FMI provider can serve this model here, and what answers the question if it cannot.
#[derive(Clone, Debug, PartialEq)]
pub enum Availability {
    /// A reviewed, self-tested provider is installed.
    Available {
        /// The provider that would run it.
        tool: Tool,
    },
    /// No provider can serve it. This is a missing capability, not a wrong answer.
    Unavailable {
        /// Why, in a builder's words.
        reason: String,
        /// The native procedure that still answers the required question.
        native_alternative: Option<String>,
    },
}

/// The native procedure that answers the housing-temperature question with no FMU at all.
pub const NATIVE_ALTERNATIVE: &str =
    "the native insulated-body comparison in stage 17: hold the loop loss constant over the same \
     interval and integrate it into the declared heat capacity";

/// Report FMI support separately from support in a stock installation.
///
/// A stock installation has no FMI provider, and that is reported as unavailable *with* the native
/// alternative, because every affected operation must still run against the original acceptance
/// limits without the addition, its account, keys or services. A provider that reports a version
/// but has not passed its reference self-test earns no approval, and a model whose declined
/// features this adapter cannot serve is unavailable whatever is installed.
pub fn availability(fmu: &Fmu, provider: Option<&Tool>) -> Availability {
    let Some(tool) = provider else {
        return Availability::Unavailable {
            reason: format!(
                "no FMI provider is installed, so {} cannot run here; every native experiment \
                 stays available",
                fmu.id
            ),
            native_alternative: Some(NATIVE_ALTERNATIVE.to_owned()),
        };
    };
    if !tool.self_tested {
        return Availability::Unavailable {
            reason: format!(
                "the {} provider has not passed its reference self-test; a version string earns no \
                 approval",
                tool.id
            ),
            native_alternative: Some(NATIVE_ALTERNATIVE.to_owned()),
        };
    }
    if !fmu.runnable() {
        return Availability::Unavailable {
            reason: format!(
                "{} needs features this adapter declines: {}",
                fmu.id,
                fmu.unsupported.join("; ")
            ),
            native_alternative: Some(NATIVE_ALTERNATIVE.to_owned()),
        };
    }
    Availability::Available { tool: tool.clone() }
}

/// Whether the model can be rebuilt from source that travels with it.
///
/// Agreement is not reproducibility. A compiled-only FMU that matches the native prediction to the
/// last digit is still a binary nobody here can rebuild, so this answers only whether the source is
/// available and never whether the numbers agreed.
pub fn reproducible(fmu: &Fmu) -> bool {
    fmu.rights.source_available
}

/// The comparison of a native prediction against an external one over the same inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    /// The largest absolute difference found at a shared instant.
    pub max_absolute: f64,
    /// The time, in seconds, where that difference was found.
    pub at: f64,
    /// Whether the two agree within the tolerance **over the same inputs**: a series that does not
    /// cover the same instants is not within tolerance, whatever the shared points say.
    pub within: bool,
    /// The instants only the native series covers.
    pub native_only: Vec<f64>,
    /// The instants only the external series covers.
    pub external_only: Vec<f64>,
}

/// Compare the native prediction against the external one over the same inputs.
///
/// The two series stay distinguishable: shared instants are compared, and the instants only one of
/// them covers are reported on their own rather than interpolated into agreement. A series that
/// does not cover the same inputs cannot be `within` tolerance, because the comparison was never
/// made at all.
pub fn comparison(native: &[(f64, f64)], external: &[(f64, f64)], tolerance: f64) -> Comparison {
    let mut max_absolute = 0.0f64;
    let mut at = f64::NAN;
    let mut native_only = Vec::new();
    for (time, value) in native {
        match external
            .iter()
            .find(|(other, _)| (other - time).abs() <= TIME_TOLERANCE_S)
        {
            None => native_only.push(*time),
            Some((_, other)) => {
                let difference = (other - value).abs();
                if at.is_nan() || difference > max_absolute {
                    max_absolute = difference;
                    at = *time;
                }
            }
        }
    }
    let external_only = external
        .iter()
        .filter(|(time, _)| {
            !native
                .iter()
                .any(|(other, _)| (other - time).abs() <= TIME_TOLERANCE_S)
        })
        .map(|(time, _)| *time)
        .collect::<Vec<f64>>();
    let shared = native.len() - native_only.len();
    Comparison {
        max_absolute,
        at: if at.is_nan() { 0.0 } else { at },
        within: shared > 0
            && native_only.is_empty()
            && external_only.is_empty()
            && max_absolute <= tolerance,
        native_only,
        external_only,
    }
}

/// Two independent claims about one external run.
///
/// An adapter that reproduces a reference sequence exactly passes the *exchange* check and says
/// nothing about accuracy: the same result can miss a tolerance against the analytical answer.
/// Replaying an inaccurate calculation exactly cannot make it accurate.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdicts {
    /// Did the adapter reproduce the external model's own sequence?
    pub exchange: Comparison,
    /// Did that sequence answer the question correctly?
    pub numerical: Comparison,
}

/// Judge the exchange and the numerical accuracy separately, over the same instants.
pub fn verdicts(
    native: &[(f64, f64)],
    external: &[(f64, f64)],
    analytical: &[(f64, f64)],
    exchange_tolerance: f64,
    numerical_tolerance: f64,
) -> Verdicts {
    Verdicts {
        exchange: comparison(native, external, exchange_tolerance),
        numerical: comparison(analytical, external, numerical_tolerance),
    }
}

/// What one communication step actually did.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// The requested point was reached within the clock resolution.
    Reached,
    /// The model stopped earlier at its last successful time, with an event. Peers that advanced
    /// farther must be rolled back to the agreed earlier boundary and the event processed once.
    Early {
        /// The last time the model actually reached, in seconds.
        last_successful_s: f64,
    },
    /// The model reported a time past the requested point, which is never accepted.
    Overshot {
        /// The time it reported, in seconds.
        reported_s: f64,
    },
}

/// Absolute Lince nanoseconds as FMI seconds, converted at the boundary and nowhere else.
pub fn to_fmi_seconds(ns: i128) -> f64 {
    ns as f64 / 1_000_000_000.0
}

/// Check the returned time before accepting the step.
///
/// An unmet communication point is never reported as reached: a return short of the request is
/// [`Step::Early`] and a return past it is [`Step::Overshot`], both of which the master must handle
/// rather than record as progress.
pub fn accept_step(requested_ns: i128, returned_s: f64, resolution_ns: i128) -> Step {
    let requested_s = to_fmi_seconds(requested_ns);
    let resolution_s = to_fmi_seconds(resolution_ns.abs());
    let difference = returned_s - requested_s;
    if difference.abs() <= resolution_s {
        Step::Reached
    } else if difference < 0.0 {
        Step::Early {
            last_successful_s: returned_s,
        }
    } else {
        Step::Overshot {
            reported_s: returned_s,
        }
    }
}

/// The communication points for one interval, landing on every edge.
///
/// An edge that is not a multiple of the interval ends the active interval there. A fixed-step
/// model cannot do that, so this refuses rather than moving the edge: never silently move a
/// 350 ms edge to 400 ms. The refusal names the edge and the two points it falls between, so a
/// builder can choose a compatible schedule instead.
pub fn schedule(
    interval_ms: u64,
    edges_ms: &[u64],
    end_ms: u64,
    fmu: &Fmu,
) -> Result<Vec<u64>, Error> {
    if interval_ms == 0 {
        return Err(Error::Refused(
            "a communication interval of zero never advances".to_owned(),
        ));
    }
    let mut points: BTreeSet<u64> = (0..=end_ms / interval_ms)
        .map(|step| step * interval_ms)
        .collect();
    for &edge in edges_ms.iter().chain(std::iter::once(&end_ms)) {
        if edge > end_ms {
            return Err(Error::Refused(format!(
                "the edge at {edge} ms lies past the end of the interval at {end_ms} ms"
            )));
        }
        if edge % interval_ms != 0 && !fmu.capabilities.can_handle_variable_step {
            let before = edge - edge % interval_ms;
            let after = before + interval_ms;
            return Err(Error::Refused(format!(
                "{} declares no canHandleVariableCommunicationStepSize, so it cannot end an \
                 interval at {edge} ms between {before} ms and {after} ms; choose a compatible \
                 schedule rather than moving the edge to {after} ms",
                fmu.id
            )));
        }
        points.insert(edge);
    }
    Ok(points.into_iter().collect())
}

/// The temperature an insulated body reaches, in kelvin.
///
/// `energy_j` joules entering a body of `heat_capacity_j_per_k` joules per kelvin raises it by
/// their quotient. The loss already counted as wire loss becomes stored heat; it is not subtracted
/// a second time.
pub fn insulated_body(initial_k: f64, heat_capacity_j_per_k: f64, energy_j: f64) -> f64 {
    initial_k + energy_j / heat_capacity_j_per_k
}

/// The energy a sequence of constant-power segments delivers, in joules.
///
/// Each segment is a power in watts and a duration in seconds. A switched load is a sequence, and
/// the boundary between two segments is a communication point the schedule must land on.
pub fn energy_joules(segments: &[(f64, f64)]) -> f64 {
    segments
        .iter()
        .map(|(power_w, seconds)| power_w * seconds)
        .sum()
}

/// The dependency inventory entry for one FMU.
///
/// An FMU always lands in `requirements/dependencies.json`: with its origin, revision, digest when
/// available, licence, redistribution status, reason, affected operations and replacement path.
/// `included: false` says only that the model bytes are absent; the replacement path must still
/// answer the required question. Unverified terms stay unknown, which is what blocks adoption from
/// Custom onward.
pub fn inventory_item(fmu: &Fmu) -> Item {
    let mut affects: Vec<String> = fmu
        .outputs()
        .iter()
        .map(|variable| format!("repeat the {} run of {}", variable.name, fmu.id))
        .collect();
    if affects.is_empty() {
        affects.push(format!("repeat the {} comparison", fmu.id));
    }
    Item {
        affects,
        alternative: Some(NATIVE_ALTERNATIVE.to_owned()),
        digest_scope: fmu
            .provenance
            .sha256
            .as_ref()
            .map(|_| "the packaged FMU archive".to_owned()),
        id: fmu.id.clone(),
        included: fmu.provenance.path.is_some(),
        kind: fmu.kind.id().to_owned(),
        license: fmu.rights.licence.clone(),
        origin: if fmu.provenance.instantiation_token.is_empty() {
            format!("modelDescription.xml of {}", fmu.provenance.model_identifier)
        } else {
            format!(
                "modelDescription.xml of {} at {}",
                fmu.provenance.model_identifier, fmu.provenance.instantiation_token
            )
        },
        reason: Some(fmu.rights.notes.clone()),
        redistribution: fmu.rights.redistribute.id().to_owned(),
        revision: fmu.revision.clone(),
        sha256: fmu.provenance.sha256.clone(),
        source: if fmu.rights.source_available {
            "source files declared in the FMU".to_owned()
        } else {
            "unavailable".to_owned()
        },
    }
}
