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

mod clock;
mod metadata;
pub mod package;
pub mod stepping;
pub mod thermal;
pub use stepping::{Capture, FmuDomain, Host, HostError, Offered, Returned, Run, RuntimeProbe};

pub const FMI_VERSION: &str = "3.0";

const ROOT: &str = "fmiModelDescription";

const EXTERNAL: [&str; 5] = ["file:", "http://", "https://", "ftp:", "//"];

pub const TIME_TOLERANCE_S: f64 = 1e-12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FmuKind {
    CoSimulation,
    ModelExchange,
    ScheduledExecution,
}

impl FmuKind {
    pub fn id(self) -> &'static str {
        match self {
            FmuKind::CoSimulation => "fmi3-co-simulation",
            FmuKind::ModelExchange => "fmi3-model-exchange",
            FmuKind::ScheduledExecution => "fmi3-scheduled-execution",
        }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Causality {
    Parameter,
    CalculatedParameter,
    Input,
    Output,
    Local,
    Independent,
    StructuralParameter,
}

impl Causality {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Variability {
    Constant,
    Fixed,
    Tunable,
    Discrete,
    Continuous,
}

impl Variability {
    pub fn id(self) -> &'static str {
        match self {
            Variability::Constant => "constant",
            Variability::Fixed => "fixed",
            Variability::Tunable => "tunable",
            Variability::Discrete => "discrete",
            Variability::Continuous => "continuous",
        }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sign {
    IntoModel,
    OutOfModel,
}

impl Sign {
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

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: String,
    pub unit: String,
    pub causality: Causality,
    pub variability: Variability,
    pub start: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub value_reference: u32,
    pub sign: Sign,
}

impl Variable {
    pub fn admits(&self, value: f64) -> bool {
        value.is_finite() && self.min.is_none_or(|lo| value >= lo)
            && self.max.is_none_or(|hi| value <= hi)
    }

    pub fn is_input(&self) -> bool {
        self.causality == Causality::Input
    }

    pub fn is_required(&self) -> bool {
        self.is_input() && self.start.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub can_get_and_set_state: bool,
    pub can_serialize_state: bool,
    pub provides_directional_derivatives: bool,
    pub can_handle_variable_step: bool,
    pub event_mode: bool,
    pub provides_intermediate_update: bool,
    pub can_return_early: bool,
    pub might_return_early: bool,
    pub needs_execution_tool: bool,
    pub single_instance: bool,
    pub internal_step_ns: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provenance {
    pub fmi_version: String,
    pub model_identifier: String,
    pub instantiation_token: String,
    pub path: Option<String>,
    pub sha256: Option<String>,
    pub platforms: Vec<String>,
    pub binary: Option<String>,
    live_tested: bool,
    runtime_tested: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Redistribute {
    Permitted,
    NotBundled,
    Unverified,
}

impl Redistribute {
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

#[derive(Clone, Debug, PartialEq)]
pub struct Rights {
    pub licence: String,
    pub source_available: bool,
    pub redistribute: Redistribute,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Feedthrough {
    Declared(Vec<String>),
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fmu {
    pub id: String,
    pub revision: String,
    pub kind: FmuKind,
    pub interface: Vec<Variable>,
    pub capabilities: Capabilities,
    pub provenance: Provenance,
    pub rights: Rights,
    pub dependencies: BTreeMap<String, Feedthrough>,
    pub unsupported: Vec<String>,
}

impl Fmu {
    pub fn inputs(&self) -> Vec<&Variable> {
        let mut inputs: Vec<&Variable> = self
            .interface
            .iter()
            .filter(|variable| variable.is_input())
            .collect();
        inputs.sort_by(|a, b| a.name.cmp(&b.name));
        inputs
    }

    pub fn outputs(&self) -> Vec<&Variable> {
        let mut outputs: Vec<&Variable> = self
            .interface
            .iter()
            .filter(|variable| variable.causality == Causality::Output)
            .collect();
        outputs.sort_by(|a, b| a.name.cmp(&b.name));
        outputs
    }

    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.interface
            .iter()
            .find(|variable| variable.name == name)
    }

    pub fn runnable(&self) -> bool {
        self.unsupported.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rollback {
    Live,
    Durable,
    ReplayOnly {
        reason: String,
    },
}

pub fn rollback(fmu: &Fmu) -> Rollback {
    if !fmu.capabilities.can_get_and_set_state {
        return Rollback::ReplayOnly {
            reason: "the description does not declare canGetAndSetFMUState".to_owned(),
        };
    }
    if !fmu.provenance.live_tested {
        return Rollback::ReplayOnly { reason:"Live state restoration has not been verified".into() };
    }
    if !fmu.capabilities.can_serialize_state {
        return Rollback::Live;
    }
    if !fmu.provenance.runtime_tested {
        return Rollback::Live;
    }
    Rollback::Durable
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLimits {
    pub max_bytes: usize,
    pub max_depth: usize,
    pub max_elements: usize,
    pub max_variables: usize,
}

impl ReadLimits {
    pub const DEFAULT: ReadLimits = ReadLimits {
        max_bytes: 1024 * 1024,
        max_depth: 32,
        max_elements: 20_000,
        max_variables: 2048,
    };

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

#[derive(Clone, Debug, PartialEq)]
struct Node {
    parent: Option<usize>,
    name: String,
    attributes: BTreeMap<String, String>,
}

impl Node {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(|value| value.trim())
    }

    fn flag(&self, name: &str) -> Result<bool, Error> {
        match self.attribute(name) {
            Some("true" | "1") => Ok(true),
            Some("false" | "0") | None => Ok(false),
            Some(v) => Err(Error::Refused(format!("Invalid boolean {name}={v} on {}", self.name))),
        }
    }
}

pub const MAX_ARCHIVE_ENTRIES: usize = 4096;
pub const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;

pub fn read_fmu(archive: &[u8], limits: ReadLimits) -> Result<Fmu, Error> {
    use std::io::Read;
    if archive.len() > MAX_ARCHIVE_BYTES {
        return Err(Error::Refused(format!("Choose an FMU up to {MAX_ARCHIVE_BYTES} bytes")));
    }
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
    let mut total=0u64;
    for index in 0..zip.len() {
        let entry=zip.by_index(index)
            .map_err(|e| Error::Refused(format!("FMU member {index} · {e}")))?;
        let name=entry.name().map_err(|e|Error::Refused(format!("an FMU entry's name: {e}")))?;
        let path=name.strip_suffix('/').unwrap_or(name.as_ref());
        if path.is_empty() || name.len()>1024 || name.chars().any(char::is_control)
            || name.contains(['\\',':']) || path.split('/').any(|part| matches!(part,""|"."|".."))
            || entry.is_symlink() || entry.enclosed_name().is_none(){
            return Err(Error::Refused(format!("Unsupported FMU path at member {index}")))
        }
        total=total.saturating_add(entry.size());
        if entry.size()>256*1024*1024 || total>512*1024*1024 {
            return Err(Error::Refused("FMU exceeds the worker's unpacked byte budget".into()))
        }
        if !entry.is_dir(){names.push(name.into_owned());}
    }
    let description = {
        let entry = zip.by_name("modelDescription.xml").map_err(|_| {
            Error::Refused("the FMU carries no modelDescription.xml".to_owned())
        })?;
        let declared = entry.size();
        let bound = limits.max_bytes.min(ReadLimits::DEFAULT.max_bytes) as u64;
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
    let build="sources/buildDescription.xml";
    let files=names.iter().map(String::as_str).collect::<BTreeSet<_>>();
    fmu.rights.source_available=if files.contains(build) {
        let mut data=Vec::new();
        let max=limits.max_bytes.min(ReadLimits::DEFAULT.max_bytes) as u64;
        zip.by_name(build).map_err(|e|Error::Refused(e.to_string()))?
            .take(max+1).read_to_end(&mut data).map_err(|e|Error::Refused(e.to_string()))?;
        if data.len() as u64>max{return Err(Error::Refused("Oversized FMI source listing".into()))}
        lists_sources(&data,&identifier,&files,&limits)?
    } else {false};
    fmu.rights.notes=if fmu.rights.source_available {
        "Declared source set present. Build and terms require review.".into()
    }else{
        "No complete source listing for this model. Distribution terms unverified.".into()
    };
    let platforms: BTreeSet<String> = names
        .iter()
        .filter_map(|name| {
            let (platform, file) = name.strip_prefix("binaries/")?.split_once('/')?;
            let (stem, extension) = file.rsplit_once('.')?;
            let (arch, os) = platform.split_once('-')?;
            (stem == identifier && !arch.is_empty()
                && arch.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && matches!((os, extension), ("linux", "so") | ("windows", "dll") | ("darwin", "dylib")))
                .then(|| platform.to_owned())
        })
        .collect();
    fmu.provenance.platforms = platforms.into_iter().collect();
    fmu.provenance.sha256 = Some(crate::session::sha256_hex(archive));
    Ok(fmu)
}

fn lists_sources(xml:&[u8],identifier:&str,files:&BTreeSet<&str>,limits:&ReadLimits)->Result<bool,Error>{
    let nodes=parse(std::str::from_utf8(xml).map_err(|e|Error::Refused(e.to_string()))?,limits)?;
    let root=nodes.first().ok_or_else(||Error::Refused("Missing FMI source description".into()))?;
    if root.name!="fmiBuildDescription" || root.attribute("fmiVersion")!=Some("3.0")
        || nodes.iter().skip(1).any(|n|n.parent.is_none()) {
        return Err(Error::Refused("Expected one FMI 3.0 build description".into()))
    }
    let mut configurations=BTreeSet::new();
    let mut sets=BTreeMap::new();
    let mut complete=true;
    for (i,node) in nodes.iter().enumerate(){
        match (node.name.as_str(),node.parent){
            ("BuildConfiguration",Some(0)) if node.attribute("modelIdentifier")==Some(identifier)=>{
                configurations.insert(i);
            }
            ("SourceFileSet",Some(parent)) if configurations.contains(&parent)=>{
                sets.insert(i,0_usize);
            }
            ("SourceFile",Some(parent)) if sets.contains_key(&parent)=>{
                let name=non_empty(node.attribute("name"),"SourceFile name")?;
                complete &= files.contains(format!("sources/{name}").as_str());
                *sets.get_mut(&parent).expect("known source set")+=1;
            }
            _=>{}
        }
    }
    Ok(complete && !sets.is_empty() && sets.values().all(|&n|n>0))
}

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
        .filter(|node| node.parent.is_none() && node.name == ROOT)
        .ok_or_else(|| {
            Error::Refused(format!(
                "the model description does not start with a <{ROOT}> element"
            ))
        })?;
    let fmi_version = root.attribute("fmiVersion").unwrap_or_default().to_owned();
    if fmi_version != FMI_VERSION {
        return Err(Error::Unsupported {
            what: format!("FMI {fmi_version}"),
            reason: format!("this adapter reads FMI {FMI_VERSION} descriptions only"),
        });
    }
    let id = metadata::identity(root, "modelName", 1024)?;
    let instantiation_token = metadata::identity(root, "instantiationToken", 4096)?;
    let revision = match root.attribute("version") {
        Some(version) if !version.is_empty() => metadata::identity(root, "version", 4096)?,
        _ => instantiation_token.clone(),
    };
    let mut unsupported = Vec::new();
    let sections = metadata::sections(&nodes)?;
    let (kind, chosen) = choose_interface(&nodes, &id, &mut unsupported)?;
    let interface = &nodes[chosen];
    let model_identifier = metadata::identifier(interface)?;
    let capabilities = metadata::capabilities(interface, &mut unsupported)?;
    let licence = match root.attribute("license") {
        Some(license) if !license.is_empty() => license.to_owned(),
        _ => "unknown".to_owned(),
    };

    let (interface_variables, dependencies) =
        metadata::variables(&nodes, &sections, &limits, &mut unsupported)?;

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
            live_tested: false,
            runtime_tested: false,
        },
        rights: Rights {
            licence,
            source_available: false,
            redistribute: Redistribute::Unverified,
            notes: "Inspect the build description and source files in the archive.".to_owned(),
        },
        dependencies,
        unsupported,
    })
}

fn non_empty(value: Option<&str>, name: &str) -> Result<String, Error> {
    match value {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => Err(Error::Refused(format!(
            "the model description declares no {name}"
        ))),
    }
}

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
            .find(|(_, node)| node.name == kind.element() && node.parent == Some(0))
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

fn parse(text: &str, limits: &ReadLimits) -> Result<Vec<Node>, Error> {
    if text.len() > limits.max_bytes.min(ReadLimits::DEFAULT.max_bytes)
        || text.chars().any(|c| c < ' ' && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(Error::Refused("Oversized XML or invalid control character".into()));
    }
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.check_end_names = true;
    config.allow_unmatched_ends = false;
    config.expand_empty_elements = false;
    config.allow_dangling_amp = false;

    let mut nodes: Vec<Node> = Vec::new();
    let mut declaration = false;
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
                let value = resolve(&reference)?;
                if parents.is_empty() || value.contains('\0') {
                    return Err(Error::Refused("Misplaced XML character reference".into()));
                }
            }
            Event::Start(start) => {
                let index = open(&mut nodes, &parents, &start, limits)?;
                parents.push(index);
            }
            Event::Empty(start) => {
                open(&mut nodes, &parents, &start, limits)?;
            }
            Event::End(_) => {
                parents.pop();
            }
            Event::Text(t) if parents.is_empty() && !t.as_ref().trim().is_empty() => {
                return Err(Error::Refused("Content outside the XML document element".into()));
            }
            Event::Decl(_) if declaration || !nodes.is_empty() => {
                return Err(Error::Refused("Misplaced XML declaration".into()));
            }
            Event::Decl(_) => declaration = true,
            Event::Text(_) | Event::Comment(_) | Event::PI(_) => (),
        }
    }
    if let Some(open) = parents.last().map(|&i| &nodes[i].name) {
        return Err(Error::Refused(format!(
            "the model description never closes <{open}>"
        )));
    }
    Ok(nodes)
}

fn open(
    nodes: &mut Vec<Node>,
    parents: &[usize],
    start: &BytesStart<'_>,
    limits: &ReadLimits,
) -> Result<usize, Error> {
    if parents.is_empty() && !nodes.is_empty() {
        return Err(Error::Refused("The XML has more than one root element".into()));
    }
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
        if value.contains('\0') {
            return Err(Error::Refused(format!("NUL in {attribute} on {name}")));
        }
        if attribute.starts_with("xmlns:") || matches!(attribute.as_str(),"license"|"description") {
            continue;
        }
        let lowered = value.trim().to_ascii_lowercase();
        if EXTERNAL.iter().any(|prefix| lowered.starts_with(prefix)) {
            return Err(Error::Refused(format!(
                "the {attribute} of <{name}> points outside the document at {value}"
            )));
        }
    }
    if nodes.len() >= limits.max_elements.min(ReadLimits::DEFAULT.max_elements) {
        return Err(Error::Refused(format!(
            "the model description has more than {} elements",
            limits.max_elements
        )));
    }
    if parents.len() >= limits.max_depth.min(ReadLimits::DEFAULT.max_depth) {
        return Err(Error::Refused(format!(
            "the model description nests deeper than {} levels at <{name}>",
            limits.max_depth
        )));
    }
    let index = nodes.len();
    nodes.push(Node {
        parent: parents.last().copied(),
        name,
        attributes,
    });
    Ok(index)
}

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

fn resolve(reference: &BytesRef<'_>) -> Result<String, Error> {
    if let Some(character) = reference.resolve_char_ref().map_err(refusal)? {
        return Ok(character.to_string());
    }
    let name: &str = reference;
    resolve_predefined_entity(name)
        .map(str::to_owned)
        .ok_or_else(|| Error::Refused(unknown_entity(name)))
}

fn unknown_entity(name: &str) -> String {
    format!(
        "the model description has the entity reference &{name};, which this reader refuses \
         outright"
    )
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub object: ObjectRef,
    pub unit: String,
    pub causality: Causality,
    pub sign: Sign,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mismatch {
    pub variable: String,
    pub port: ObjectRef,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub fmu: String,
    pub revision: String,
    pub ports: BTreeMap<String, ObjectRef>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub starts: BTreeMap<String, f64>,
    pub initial_inputs: BTreeMap<String, f64>,
    pub read: BTreeMap<String, String>,
    pub schedule_ms: Vec<u64>,
    pub origin_ns: i128,
}

impl Binding {
    pub fn with_schedule(mut self, schedule_ms: &[u64]) -> Binding {
        self.schedule_ms = schedule_ms.to_vec();
        self
    }

    pub fn at_origin(mut self, origin_ns: i128) -> Binding {
        self.origin_ns = origin_ns;
        self
    }
}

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
        initial_inputs: BTreeMap::new(),
        read,
        schedule_ms: Vec::new(),
        origin_ns: 0,
    })
}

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

fn unit_or_none(unit: &str) -> String {
    if unit.is_empty() {
        "no declared unit".to_owned()
    } else {
        unit.to_owned()
    }
}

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
        "initial_inputs": binding.initial_inputs,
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

#[derive(Clone, Debug, PartialEq)]
pub enum Availability {
    Available {
        tool: Tool,
    },
    Unavailable {
        reason: String,
        native_alternative: Option<String>,
    },
}

pub const NATIVE_ALTERNATIVE: &str =
    "the native insulated-body comparison in stage 17: hold the loop loss constant over the same \
     interval and integrate it into the declared heat capacity";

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

pub fn reproducible(fmu: &Fmu) -> bool {
    fmu.rights.source_available
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub max_absolute: f64,
    pub at: f64,
    pub within: bool,
    pub native_only: Vec<f64>,
    pub external_only: Vec<f64>,
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct Verdicts {
    pub exchange: Comparison,
    pub numerical: Comparison,
}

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

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Invalid,
    Reached,
    Early {
        last_successful_s: f64,
    },
    Overshot {
        reported_s: f64,
    },
}

pub fn to_fmi_seconds(ns: i128) -> f64 {
    ns as f64 / 1_000_000_000.0
}

pub fn accept_step(requested_ns: i128, returned_s: f64, resolution_ns: i128) -> Step {
    clock::accept(requested_ns, returned_s, resolution_ns)
}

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
    if end_ms==0 || end_ms/interval_ms>=thermal::MAX_POINTS as u64 || edges_ms.len()>thermal::MAX_POINTS {
        return Err(Error::Refused(format!("Choose a positive duration and at most {} communication points",thermal::MAX_POINTS)));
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
            let after = u128::from(before) + u128::from(interval_ms);
            return Err(Error::Refused(format!(
                "{} declares no canHandleVariableCommunicationStepSize, so it cannot end an \
                 interval at {edge} ms between {before} ms and {after} ms; choose a compatible \
                 schedule rather than moving the edge to {after} ms",
                fmu.id
            )));
        }
        points.insert(edge);
        if points.len()>thermal::MAX_POINTS{return Err(Error::Refused("Too many distinct communication instants".into()))}
    }
    let points = points.into_iter().collect::<Vec<_>>();
    clock::validate(&points, &fmu.capabilities, 0)?;
    Ok(points)
}

pub fn insulated_body(initial_k: f64, heat_capacity_j_per_k: f64, energy_j: f64) -> f64 {
    initial_k + energy_j / heat_capacity_j_per_k
}

pub fn energy_joules(segments: &[(f64, f64)]) -> f64 {
    segments
        .iter()
        .map(|(power_w, seconds)| power_w * seconds)
        .sum()
}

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
        id: fmu.provenance.sha256.as_deref().map(package::id).unwrap_or_else(|| fmu.id.clone()),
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
            "source files listed and present in the FMU".to_owned()
        } else {
            "unavailable".to_owned()
        },
    }
}
