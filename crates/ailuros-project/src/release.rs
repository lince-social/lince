pub mod kit;
pub mod sheet;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;


use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::path::PackagePath;
use lince_ailuros_package::write::Member;
use lince_ecad::fabrication_review::{ReadLimits, Readback, readback_ipc2581};

use crate::check::{Finding, Severity};
use crate::dependencies::{Blocked, Obligation, Purpose, Review, absolute_path_in, privacy::public_text};
use crate::objects::{ObjectRef, Quantity};
use crate::{Error, RevisionId};

pub const DIRECTORY: &str = "release/";

pub const POSITION_TOLERANCE_MM: f64 = 0.001;

pub const DIAMETER_TOLERANCE_MM: f64 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    Top,
    Bottom,
}

impl Side {
    pub fn id(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }

    pub fn layer(self) -> &'static str {
        match self {
            Side::Top => "F.Cu",
            Side::Bottom => "B.Cu",
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Board,
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeliveryKind {
    Board,
    Mount,
    Kit,
    ProgrammedUnit,
    Drawing,
}

impl DeliveryKind {
    pub fn id(self) -> &'static str {
        match self {
            DeliveryKind::Board => "board",
            DeliveryKind::Mount => "mount",
            DeliveryKind::Kit => "kit",
            DeliveryKind::ProgrammedUnit => "programmed-unit",
            DeliveryKind::Drawing => "drawing",
        }
    }
}

impl fmt::Display for DeliveryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sensitive {
    Credential,
    ProvisioningState,
    ConfidentialTerms,
}

impl Sensitive {
    pub fn id(self) -> &'static str {
        match self {
            Sensitive::Credential => "credential",
            Sensitive::ProvisioningState => "provisioning-state",
            Sensitive::ConfidentialTerms => "confidential-terms",
        }
    }

    pub fn why(self) -> &'static str {
        match self {
            Sensitive::Credential => "a private credential never travels in a shared copy",
            Sensitive::ProvisioningState => {
                "provisioning state belongs to the unit that was programmed, not to the design"
            }
            Sensitive::ConfidentialTerms => "the terms may not be passed on",
        }
    }
}

impl fmt::Display for Sensitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Produced {
    pub role: Role,
    pub bytes: Vec<u8>,
    pub inputs: Vec<ObjectRef>,
    pub producer: String,
    pub sha256: String,
    pub at: RevisionId,
    pub depends: Vec<String>,
    pub sensitive: Option<Sensitive>,
    pub basis: Option<Basis>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Basis {
    pub units: String,
    pub origin: String,
    pub process: String,
}

impl Basis {
    pub fn new(units: &str, origin: &str, process: &str) -> Basis {
        Basis {
            units: units.to_owned(),
            origin: origin.to_owned(),
            process: process.to_owned(),
        }
    }

    pub fn stated(&self) -> bool {
        [&self.units, &self.origin, &self.process]
            .iter()
            .all(|part| !part.trim().is_empty())
    }

    pub fn text(&self) -> String {
        format!("{} · origin {} · process {}", self.units, self.origin, self.process)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exception {
    pub what: String,
    pub approved_by: String,
    pub reason: String,
}

impl Exception {
    pub fn text(&self) -> String {
        format!("{} — approved by {}: {}", self.what, self.approved_by, self.reason)
    }
}

impl Produced {
    pub fn new(
        bytes: Vec<u8>,
        inputs: Vec<ObjectRef>,
        producer: &str,
        at: &RevisionId,
    ) -> Produced {
        let sha256 = digest(&bytes);
        Produced {
            role: Role::Derived,
            bytes,
            inputs,
            producer: producer.to_owned(),
            sha256,
            at: at.clone(),
            depends: Vec::new(),
            sensitive: None,
            basis: None,
        }
    }

    pub fn based_on(mut self, basis: Basis) -> Produced {
        self.basis = Some(basis);
        self
    }

    pub fn depending_on(mut self, items: &[&str]) -> Produced {
        self.depends = items.iter().map(|item| (*item).to_owned()).collect();
        self.depends.sort();
        self.depends.dedup();
        self
    }

    pub fn restricted(mut self, why: Sensitive) -> Produced {
        self.sensitive = Some(why);
        self
    }

    pub fn input_paths(&self) -> Vec<PackagePath> {
        let mut paths = Vec::new();
        for input in &self.inputs {
            if let Some(path) = input.path()
                && let Ok(path) = PackagePath::new(path)
                && !paths.contains(&path)
            {
                paths.push(path);
            }
        }
        paths
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineItem {
    pub part: ObjectRef,
    pub reference: String,
    pub quantity: u32,
    pub from: Vec<ObjectRef>,
    pub substitutes: Vec<ObjectRef>,
}

impl LineItem {
    pub fn add_substitute(&mut self, object: ObjectRef) {
        if !self.substitutes.contains(&object) {
            self.substitutes.push(object);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialUse {
    pub region: ObjectRef,
    pub material: String,
    pub revision: String,
    pub finish: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToleranceNote {
    pub feature: ObjectRef,
    pub nominal: Quantity,
    pub limits: (Quantity, Quantity),
}

impl ToleranceNote {
    pub fn new(
        feature: ObjectRef,
        nominal: Quantity,
        low: Quantity,
        high: Quantity,
    ) -> Result<ToleranceNote, Error> {
        if nominal.unit != low.unit || nominal.unit != high.unit {
            return Err(Error::Refused(format!(
                "the dimension of {feature} is {} but its limits are {} and {}; a tolerance is in \
                 the nominal's unit",
                nominal.unit, low.unit, high.unit
            )));
        }
        if low.value > high.value {
            return Err(Error::Refused(format!(
                "the limits of {feature} run from {} down to {}",
                low.text, high.text
            )));
        }
        if nominal.value < low.value || nominal.value > high.value {
            return Err(Error::Refused(format!(
                "the nominal {} of {feature} is outside its limits {} to {}",
                nominal.text, low.text, high.text
            )));
        }
        Ok(ToleranceNote {
            feature,
            nominal,
            limits: (low, high),
        })
    }

    pub fn admits(&self, value: f64) -> bool {
        value >= self.limits.0.value && value <= self.limits.1.value
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InspectionStep {
    pub id: String,
    pub what: String,
    pub method: String,
    pub acceptance: String,
    pub evidence: Option<ObjectRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacementCheck {
    pub reference: String,
    pub side: Side,
    pub mirrored: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceCheck {
    pub path: PackagePath,
    pub inspected: String,
    pub found: String,
}

impl SourceCheck {
    pub fn changed(&self) -> bool {
        self.inspected != self.found
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Firmware {
    pub artifact: ObjectRef,
    pub target: String,
    pub sha256: String,
    pub installed: Option<Installation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Installation {
    pub unit: ObjectRef,
    pub at: String,
    pub by: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UnitChange {
    Substitution {
        reference: String,
        from: ObjectRef,
        to: ObjectRef,
    },
    Exchange {
        reference: String,
        removed: ObjectRef,
        installed: ObjectRef,
        revision: RevisionId,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub sheet: String,
    pub views: Vec<String>,
    pub dimensions: Vec<ToleranceNote>,
    pub notes: Vec<String>,
}

pub type Island = BTreeSet<String>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PadCentre {
    pub x_mm: f64,
    pub y_mm: f64,
    pub side: Side,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drill {
    pub from_layer: String,
    pub to_layer: String,
    pub diameter_mm: f64,
    pub plated: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub frame: Frame,
    pub islands: BTreeSet<Island>,
    pub pads: BTreeMap<String, PadCentre>,
    pub drills: Vec<Drill>,
}

impl Geometry {
    pub fn empty() -> Geometry {
        Geometry {
            frame: Frame::Board,
            islands: BTreeSet::new(),
            pads: BTreeMap::new(),
            drills: Vec::new(),
        }
    }

    pub fn in_board_frame(&self) -> Geometry {
        let flip = match self.frame {
            Frame::Board => 1.0,
            Frame::Export => -1.0,
        };
        Geometry {
            frame: Frame::Board,
            islands: self.islands.clone(),
            pads: self
                .pads
                .iter()
                .map(|(name, centre)| {
                    (
                        name.clone(),
                        PadCentre {
                            x_mm: centre.x_mm,
                            y_mm: flip * centre.y_mm,
                            side: centre.side,
                        },
                    )
                })
                .collect(),
            drills: self.drills.clone(),
        }
    }

    pub fn island(contacts: &[&str]) -> Island {
        contacts
            .iter()
            .map(|contact| (*contact).to_owned())
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReadbackResult {
    pub placements: usize,
    pub component_holes: usize,
    pub vias: usize,
    pub groups: usize,
    pub geometry: Geometry,
    pub mismatches: Vec<Finding>,
}

impl ReadbackResult {
    pub fn counts(
        placements: usize,
        component_holes: usize,
        vias: usize,
        groups: usize,
    ) -> ReadbackResult {
        ReadbackResult {
            placements,
            component_holes,
            vias,
            groups,
            geometry: Geometry::empty(),
            mismatches: Vec::new(),
        }
    }

    pub fn plated_holes(&self) -> usize {
        self.component_holes + self.vias
    }
}

pub trait Reader {
    fn reconstruct(&self, bytes: &[u8]) -> Result<ReadbackResult, Error>;
}

pub fn read_back(reader: Option<&dyn Reader>, bytes: &[u8]) -> Result<ReadbackResult, Error> {
    match reader {
        Some(reader) => reader.reconstruct(bytes),
        None => Err(Error::Unavailable {
            capability: "job.fabrication-readback",
            reason: "no independent reader is installed, so the delivery cannot be reconstructed; \
                     the previous readback stays inspectable"
                .to_owned(),
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ipc2581 {
    pub limits: ReadLimits,
    pub copper_layers: usize,
}

impl Ipc2581 {
    pub fn two_sided() -> Ipc2581 {
        Ipc2581 {
            limits: ReadLimits::default(),
            copper_layers: 2,
        }
    }
}

impl Reader for Ipc2581 {
    fn reconstruct(&self, bytes: &[u8]) -> Result<ReadbackResult, Error> {
        let xml = std::str::from_utf8(bytes)
            .map_err(|error| Error::Refused(format!("the delivery is not UTF-8: {error}")))?;
        let readback = readback_ipc2581(xml, self.limits).map_err(Error::Refused)?;
        Ok(from_readback(&readback, self.copper_layers))
    }
}

pub fn from_readback(readback: &Readback, copper_layers: usize) -> ReadbackResult {
    let mut mismatches = Vec::new();
    let mut pads = BTreeMap::new();
    let face_of = |layer: usize| {
        if layer == 0 {
            Some(Side::Top)
        } else if copper_layers > 0 && layer == copper_layers - 1 {
            Some(Side::Bottom)
        } else {
            None
        }
    };
    let mounted: BTreeMap<&str, Side> = readback
        .placements
        .iter()
        .filter_map(|(reference, _, _, side)| match side {
            lince_ecad::Side::Top => Some((reference.as_str(), Side::Top)),
            lince_ecad::Side::Bottom => Some((reference.as_str(), Side::Bottom)),
            lince_ecad::Side::Both => None,
        })
        .collect();
    let mut lands: BTreeMap<&str, Vec<(lince_ecad::Point, usize)>> = BTreeMap::new();
    for (pin, at, layer) in &readback.pads {
        lands.entry(pin.as_str()).or_default().push((*at, *layer));
    }
    for (pin, lands) in lands {
        let centre = lands[0].0;
        let faces: BTreeSet<Side> = lands
            .iter()
            .filter_map(|(_, layer)| face_of(*layer))
            .collect();
        let through = faces.len() == 2 && lands.iter().all(|(at, _)| *at == centre);
        let side = if through {
            let reference = pin.rsplit_once('.').map_or(pin, |(reference, _)| reference);
            match mounted.get(reference) {
                Some(side) => Ok(*side),
                None => Err(format!(
                    "the through land {pin} belongs to no component the delivery places on a face"
                )),
            }
        } else if let [(_, layer)] = lands.as_slice() {
            face_of(*layer).ok_or_else(|| {
                format!(
                    "the delivery puts the land {pin} on copper layer {layer}, which is not a face \
                     of a {copper_layers} layer stack"
                )
            })
        } else {
            Err(format!(
                "the delivery gives the land {pin} {} placements that do not form one through land",
                lands.len()
            ))
        };
        match side {
            Ok(side) => {
                pads.insert(
                    pin.to_owned(),
                    PadCentre {
                        x_mm: millimetres(centre[0]),
                        y_mm: millimetres(centre[1]),
                        side,
                    },
                );
            }
            Err(text) => mismatches.push(Finding::plain(
                "workshop_delivery.face.failed",
                Severity::Error,
                Vec::new(),
                &text,
            )),
        }
    }
    let drills = readback.drills.iter().map(|(_,hole,plated,from,to)| Drill {
        from_layer: from.clone(),
        to_layer: to.clone(),
        diameter_mm: millimetres(hole.drill()),
        plated: *plated,
    }).collect();
    ReadbackResult {
        placements: readback.placements.len(),
        component_holes: readback
            .holes
            .iter()
            .filter(|(_, _, plated)| *plated)
            .count(),
        vias: readback.vias.len(),
        groups: readback.nets.len(),
        geometry: Geometry {
            frame: Frame::Export,
            islands: readback.groups.iter().cloned().collect(),
            pads,
            drills,
        },
        mismatches,
    }
}

pub fn millimetres(nanometres: i64) -> f64 {
    nanometres as f64 / 1_000_000.0
}

pub fn check_readback(expected: &ReadbackResult, observed: &ReadbackResult) -> Vec<Finding> {
    let mut findings = observed.mismatches.clone();
    let counts: [(&'static str, &str, usize, usize); 4] = [
        (
            "workshop_delivery.placements.failed",
            "placements",
            expected.placements,
            observed.placements,
        ),
        (
            "workshop_delivery.component-holes.failed",
            "plated component holes",
            expected.component_holes,
            observed.component_holes,
        ),
        (
            "workshop_delivery.vias.failed",
            "vias",
            expected.vias,
            observed.vias,
        ),
        (
            "workshop_delivery.groups.failed",
            "connected groups",
            expected.groups,
            observed.groups,
        ),
    ];
    for (id, unit, want, got) in counts {
        if want != got {
            findings.push(Finding {
                id,
                severity: Severity::Error,
                objects: Vec::new(),
                expected: Some(Quantity::new(want as f64, unit)),
                observed: Some(Quantity::new(got as f64, unit)),
                evidence: Vec::new(),
                text: format!("the delivery reads back {got} {unit}, not {want}"),
            });
        }
    }
    let want = expected.geometry.in_board_frame();
    let got = observed.geometry.in_board_frame();
    if observed.groups != got.islands.len() && !got.islands.is_empty() {
        findings.push(Finding {
            id: "workshop_delivery.continuity.failed",
            severity: Severity::Error,
            objects: Vec::new(),
            expected: Some(Quantity::new(observed.groups as f64, "connected groups")),
            observed: Some(Quantity::new(got.islands.len() as f64, "copper islands")),
            evidence: Vec::new(),
            text: format!(
                "the delivery declares {} connected groups and its copper reconstructs into {} \
                 islands; net assignments alone cannot prove physical continuity",
                observed.groups,
                got.islands.len()
            ),
        });
    }
    if want.islands != got.islands {
        for island in want.islands.difference(&got.islands) {
            findings.push(Finding::plain(
                "workshop_delivery.islands.failed",
                Severity::Error,
                Vec::new(),
                &format!(
                    "the copper joining {} is not continuous in the delivery",
                    join(island)
                ),
            ));
        }
        for island in got.islands.difference(&want.islands) {
            findings.push(Finding::plain(
                "workshop_delivery.islands.failed",
                Severity::Error,
                Vec::new(),
                &format!(
                    "the delivery joins {} by copper that the accepted layout does not",
                    join(island)
                ),
            ));
        }
    }
    for (name, centre) in &want.pads {
        match got.pads.get(name) {
            None => findings.push(Finding::plain(
                "workshop_delivery.pad-centre.failed",
                Severity::Error,
                Vec::new(),
                &format!("the delivery has no pad {name}"),
            )),
            Some(found) => {
                let dx = (found.x_mm - centre.x_mm).abs();
                let dy = (found.y_mm - centre.y_mm).abs();
                if dx > POSITION_TOLERANCE_MM || dy > POSITION_TOLERANCE_MM {
                    findings.push(Finding {
                        id: "workshop_delivery.pad-centre.failed",
                        severity: Severity::Error,
                        objects: Vec::new(),
                        expected: Some(Quantity::displayed(
                            centre.y_mm,
                            "mm",
                            &format!("{} mm, {} mm", centre.x_mm, centre.y_mm),
                        )),
                        observed: Some(Quantity::displayed(
                            found.y_mm,
                            "mm",
                            &format!("{} mm, {} mm", found.x_mm, found.y_mm),
                        )),
                        evidence: Vec::new(),
                        text: format!(
                            "pad {name} is {dx} mm by {dy} mm away from its accepted centre in the \
                             board frame"
                        ),
                    });
                }
                if found.side != centre.side {
                    findings.push(Finding::plain(
                        "workshop_delivery.face.failed",
                        Severity::Error,
                        Vec::new(),
                        &format!(
                            "pad {name} is on the {} face and the accepted layout puts it on the \
                             {} face",
                            found.side, centre.side
                        ),
                    ));
                }
            }
        }
    }
    for name in got.pads.keys() {
        if !want.pads.contains_key(name) {
            findings.push(Finding::plain(
                "workshop_delivery.pad-centre.failed",
                Severity::Error,
                Vec::new(),
                &format!("the delivery has a pad {name} that the accepted layout does not"),
            ));
        }
    }
    findings.extend(drill_findings(&want.drills, &got.drills));
    findings
}

fn drill_findings(want: &[Drill], got: &[Drill]) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut remaining: Vec<&Drill> = got.iter().collect();
    for drill in want {
        match remaining.iter().position(|other| same_drill(drill, other)) {
            Some(index) => {
                remaining.remove(index);
            }
            None => findings.push(Finding::plain(
                "workshop_delivery.drill-span.failed",
                Severity::Error,
                Vec::new(),
                &format!(
                    "the delivery has no {} {} mm drill from {} to {}",
                    if drill.plated { "plated" } else { "unplated" },
                    drill.diameter_mm,
                    drill.from_layer,
                    drill.to_layer
                ),
            )),
        }
    }
    for drill in remaining {
        findings.push(Finding::plain(
            "workshop_delivery.drill-span.failed",
            Severity::Error,
            Vec::new(),
            &format!(
                "the delivery has a {} {} mm drill from {} to {} that the accepted layout does not",
                if drill.plated { "plated" } else { "unplated" },
                drill.diameter_mm,
                drill.from_layer,
                drill.to_layer
            ),
        ));
    }
    findings
}

fn same_drill(a: &Drill, b: &Drill) -> bool {
    a.from_layer == b.from_layer
        && a.to_layer == b.to_layer
        && a.plated == b.plated
        && (a.diameter_mm - b.diameter_mm).abs() <= DIAMETER_TOLERANCE_MM
}

fn join(island: &Island) -> String {
    island.iter().cloned().collect::<Vec<_>>().join(", ")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Blocking {
    MissingCheck {
        id: String,
        what: String,
    },
    ChangedSource {
        path: String,
        inspected: String,
        found: String,
    },
    MirroredPlacement {
        reference: String,
        side: &'static str,
    },
    MissingReview {
        item: String,
    },
    ForeignRevision {
        path: String,
        revision: RevisionId,
    },
    Substitution {
        reference: String,
        replaces: String,
    },
    Unresolved(Blocked),
    Unbound {
        path: String,
    },
}

impl fmt::Display for Blocking {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Blocking::MissingCheck { id, what } => {
                write!(f, "{id} has no recorded observation: {what}")
            }
            Blocking::ChangedSource {
                path,
                inspected,
                found,
            } => write!(
                f,
                "{path} was inspected at {inspected} and now holds {found}"
            ),
            Blocking::MirroredPlacement { reference, side } => write!(
                f,
                "{reference} on the {side} face is reflected relative to the accepted layout"
            ),
            Blocking::MissingReview { item } => {
                write!(f, "{item} has no entry in the dependency review")
            }
            Blocking::ForeignRevision { path, revision } => {
                write!(f, "{path} was produced from revision {revision}")
            }
            Blocking::Substitution {
                reference,
                replaces,
            } => write!(
                f,
                "{reference} substitutes {replaces}; a design substitution produces a new release"
            ),
            Blocking::Unresolved(blocked) => write!(f, "{blocked}"),
            Blocking::Unbound { path } => write!(
                f,
                "{path} states no units, origin or process assumptions, so what its numbers mean \
                 does not travel with it"
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Accepted {
    pub revision: RevisionId,
    pub digest: String,
    pub at: String,
}

pub fn restore<'a>(history: &'a [Accepted], at: &RevisionId) -> Option<&'a Accepted> {
    history
        .iter()
        .filter(|accepted| accepted.revision == *at)
        .max_by(|a, b| a.at.cmp(&b.at))
}

pub fn last_accepted(history: &[Accepted]) -> Option<&Accepted> {
    history.iter().max_by(|a, b| a.at.cmp(&b.at))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub part: ObjectRef,
    pub quantity: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Movement {
    pub part: ObjectRef,
    pub quantity: i32,
    pub confirmed: bool,
}

pub fn confirmed(movements: &[Movement]) -> Vec<Movement> {
    movements
        .iter()
        .filter(|movement| movement.confirmed)
        .cloned()
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview2 {
    pub files: Vec<(PackagePath, Role, String)>,
    pub parts: usize,
    pub unresolved: usize,
    pub excluded: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shared2 {
    pub included: Vec<PackagePath>,
    pub excluded: Vec<(PackagePath, String)>,
    pub needs_review: Vec<PackagePath>,
    pub notices: Vec<Obligation>,
    pub refused: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    pub revision: RevisionId,
    pub kind: DeliveryKind,
    pub files: BTreeMap<PackagePath, Produced>,
    pub parts: Vec<LineItem>,
    pub materials: Vec<MaterialUse>,
    pub tolerances: Vec<ToleranceNote>,
    pub inspection: Vec<InspectionStep>,
    pub readback: Option<ReadbackResult>,
    pub unresolved: Vec<Blocked>,
    pub placements: Vec<PlacementCheck>,
    pub sources: Vec<SourceCheck>,
    pub firmware: Option<Firmware>,
    pub changes: Vec<UnitChange>,
    pub exceptions: Vec<Exception>,
}

impl Delivery {
    pub fn new(revision: &RevisionId, kind: DeliveryKind) -> Delivery {
        Delivery {
            revision: revision.clone(),
            kind,
            files: BTreeMap::new(),
            parts: Vec::new(),
            materials: Vec::new(),
            tolerances: Vec::new(),
            inspection: Vec::new(),
            readback: None,
            unresolved: Vec::new(),
            placements: Vec::new(),
            sources: Vec::new(),
            firmware: None,
            changes: Vec::new(),
            exceptions: Vec::new(),
        }
    }

    pub fn approve(&mut self, exception: Exception) -> Result<(), Error> {
        for (field, value) in [
            ("what departs", &exception.what),
            ("who approved it", &exception.approved_by),
            ("why it is acceptable", &exception.reason),
        ] {
            if value.trim().is_empty() {
                return Err(Error::Refused(format!(
                    "an exception must say {field}; an unexplained exception is not an approval"
                )));
            }
            if let Some(leak) = leaked_path(value) {
                return Err(Error::Refused(format!(
                    "the exception carries the local path {leak}; it travels with every copy"
                )));
            }
        }
        if self.exceptions.contains(&exception) {
            return Err(Error::Refused(format!(
                "{} is already approved for this delivery",
                exception.what
            )));
        }
        self.exceptions.push(exception);
        Ok(())
    }

    pub fn depends(&self) -> BTreeSet<String> {
        self.files
            .values()
            .flat_map(|produced| produced.depends.iter().cloned())
            .collect()
    }

    pub fn changed_sources(&self) -> Vec<&SourceCheck> {
        self.sources
            .iter()
            .filter(|source| source.changed())
            .collect()
    }

    pub fn preview(&self) -> Preview2 {
        let mut excluded = Vec::new();
        for (path, produced) in &self.files {
            if let Some(why) = produced.sensitive {
                excluded.push(format!("{path}: {}", why.why()));
            }
            if produced.at != self.revision {
                excluded.push(format!(
                    "{path}: produced from revision {}, not {}",
                    produced.at, self.revision
                ));
            }
        }
        Preview2 {
            files: self
                .files
                .iter()
                .map(|(path, produced)| (path.clone(), produced.role, produced.producer.clone()))
                .collect(),
            parts: self.parts.len(),
            unresolved: self.unresolved.len(),
            excluded,
        }
    }

    pub fn stage(&self) -> Result<BTreeMap<PackagePath, Member>, Error> {
        let mut staged = BTreeMap::new();
        for (path, produced) in &self.files {
            if !path.as_str().starts_with(DIRECTORY) {
                return Err(Error::Refused(format!(
                    "{path} is not under {DIRECTORY}; a delivery is one coherent set there"
                )));
            }
            if produced.role != Role::Derived {
                return Err(Error::Refused(format!(
                    "{path} is marked {} and a delivery output is generated; declare it derived \
                     with its inputs and producer",
                    produced.role.as_str()
                )));
            }
            if produced.at != self.revision {
                return Err(Error::Refused(format!(
                    "{path} was produced from revision {}, not {}; one delivery belongs to one \
                     inspected revision",
                    produced.at, self.revision
                )));
            }
            if produced.producer.trim().is_empty() {
                return Err(Error::Refused(format!(
                    "{path} names no producing tool; a derived member records the tool and version"
                )));
            }
            let inputs = produced.input_paths();
            if inputs.is_empty() {
                return Err(Error::Refused(format!(
                    "{path} names no input path; trace each output back to the geometry, circuit \
                     and process it depends on"
                )));
            }
            if digest(&produced.bytes) != produced.sha256 {
                return Err(Error::Refused(format!(
                    "the digest recorded for {path} does not cover its bytes"
                )));
            }
            staged.insert(
                path.clone(),
                Member::derived(produced.bytes.clone(), inputs, produced.producer.clone()),
            );
        }
        Ok(staged)
    }

    pub fn blocks(&self, inspected: &RevisionId, review: &Review) -> Vec<Blocking> {
        let mut blocking = Vec::new();
        if self.revision != *inspected {
            blocking.push(Blocking::ForeignRevision {
                path: DIRECTORY.to_owned(),
                revision: self.revision.clone(),
            });
        }
        for (path, produced) in &self.files {
            if produced.at != *inspected {
                blocking.push(Blocking::ForeignRevision {
                    path: path.to_string(),
                    revision: produced.at.clone(),
                });
            }
            if !produced.basis.as_ref().is_some_and(Basis::stated) {
                blocking.push(Blocking::Unbound {
                    path: path.to_string(),
                });
            }
        }
        for source in self.changed_sources() {
            blocking.push(Blocking::ChangedSource {
                path: source.path.to_string(),
                inspected: source.inspected.clone(),
                found: source.found.clone(),
            });
        }
        for placement in &self.placements {
            if placement.mirrored {
                blocking.push(Blocking::MirroredPlacement {
                    reference: placement.reference.clone(),
                    side: placement.side.id(),
                });
            }
        }
        for step in &self.inspection {
            if step.evidence.is_none() {
                blocking.push(Blocking::MissingCheck {
                    id: step.id.clone(),
                    what: step.what.clone(),
                });
            }
        }
        if self.kind == DeliveryKind::ProgrammedUnit {
            match &self.firmware {
                None => blocking.push(Blocking::MissingCheck {
                    id: "release.firmware-artifact".to_owned(),
                    what: "a programmed unit carries the image identity and the target it was \
                           built for"
                        .to_owned(),
                }),
                Some(firmware) if firmware.installed.is_none() => {
                    blocking.push(Blocking::MissingCheck {
                        id: "release.installation-record".to_owned(),
                        what: format!(
                            "no record says the {} image was written to a unit",
                            firmware.target
                        ),
                    });
                }
                Some(_) => {}
            }
        }
        for change in &self.changes {
            if let UnitChange::Substitution {
                reference, from, ..
            } = change
            {
                blocking.push(Blocking::Substitution {
                    reference: reference.clone(),
                    replaces: from.to_string(),
                });
            }
        }
        let reviewed: BTreeSet<&str> = review.items().into_iter().collect();
        for item in self.depends() {
            if !reviewed.contains(item.as_str()) {
                blocking.push(Blocking::MissingReview { item });
            } else if let Some(reason) = review.manufacturing_block(&item) {
                blocking.push(Blocking::Unresolved(reason));
            }
        }
        let mut unresolved = self.unresolved.clone();
        if let Err(blocked) = review.releasable(inspected) {
            unresolved.extend(blocked);
        }
        unresolved.sort();
        unresolved.dedup();
        blocking.extend(unresolved.into_iter().map(Blocking::Unresolved));
        blocking
    }

    pub fn publishable(&self, inspected: &RevisionId, review: &Review) -> bool {
        self.blocks(inspected, review).is_empty()
    }

    pub fn shareable(&self, review: &Review) -> Shared2 {
        let shared = review.for_recipient(Purpose::Manufacture);
        let mut included = Vec::new();
        let mut excluded = Vec::new();
        let mut refused = Vec::new();
        for (path, produced) in &self.files {
            if let Some(leak) = leaked_path(path.as_str()) {
                refused.push(format!(
                    "{path} carries the local path {leak}; a shared copy never leaks a local path, \
                     a credential or confidential terms"
                ));
                continue;
            }
            if !public_text(path.as_str()) || !public_text(&produced.producer) {
                refused.push("An output or its producer has a private identity.".into());
                continue;
            }
            if let Some(why) = produced.sensitive {
                excluded.push((path.clone(), why.why().to_owned()));
                continue;
            }
            let restricted: Vec<&str> = produced
                .depends
                .iter()
                .map(String::as_str)
                .filter(|item| !review.approved(item, Purpose::Manufacture))
                .collect();
            if !restricted.is_empty() {
                excluded.push((
                    path.clone(),
                    format!(
                        "it relies on {}, whose terms the review does not permit passing on",
                        restricted.join(", ")
                    ),
                ));
                continue;
            }
            included.push(path.clone());
        }
        let mut eligible: BTreeSet<_> = included.iter().cloned().collect();
        let mut consumers = BTreeMap::<PackagePath, Vec<PackagePath>>::new();
        for path in &included {
            for input in self.files[path].input_paths() {
                consumers.entry(input).or_default().push(path.clone());
            }
        }
        let mut gone: Vec<_> = self.files.keys().filter(|p| !eligible.contains(*p)).cloned().collect();
        let mut needs_review = Vec::new();
        while let Some(input) = gone.pop() {
            for path in consumers.remove(&input).into_iter().flatten() {
                if eligible.remove(&path) {
                    needs_review.push(path.clone());
                    gone.push(path);
                }
            }
        }
        needs_review.sort();
        included.retain(|p| eligible.contains(p));
        let mut notices = Vec::new();
        for notice in shared.notices {
            match leaked_path(&notice.text) {
                Some(leak) => refused.push(format!(
                    "the {} notice carries the local path {leak}",
                    notice.kind
                )),
                None => notices.push(notice),
            }
        }
        Shared2 {
            included,
            excluded,
            needs_review,
            notices,
            refused,
        }
    }

    pub fn planned(&self) -> Vec<Planned> {
        self.parts
            .iter()
            .map(|item| Planned {
                part: item.part.clone(),
                quantity: item.quantity,
            })
            .collect()
    }

    pub fn exchanges(&self) -> Vec<&UnitChange> {
        self.changes
            .iter()
            .filter(|change| matches!(change, UnitChange::Exchange { .. }))
            .collect()
    }

    pub fn drawing(&self, sheet: &str, views: &[&str]) -> Drawing {
        Drawing {
            sheet: sheet.to_owned(),
            views: views.iter().map(|view| (*view).to_owned()).collect(),
            dimensions: self.tolerances.clone(),
            notes: self
                .inspection
                .iter()
                .map(|step| format!("{}: {} ({})", step.id, step.acceptance, step.method))
                .collect(),
        }
    }
}

pub fn resolve_quantities(
    occurrences: &[ObjectRef],
    of: &dyn Fn(&ObjectRef) -> Option<String>,
) -> Vec<LineItem> {
    let mut groups: BTreeMap<String, Vec<ObjectRef>> = BTreeMap::new();
    for occurrence in occurrences {
        if let Some(part) = of(occurrence) {
            groups.entry(part).or_default().push(occurrence.clone());
        }
    }
    groups
        .into_iter()
        .filter_map(|(reference, from)| {
            let first = from.first()?;
            let part = ObjectRef {
                project: first.project.clone(),
                occurrence: Vec::new(),
                discipline: first.discipline,
                key: first.key.clone(),
            };
            Some(LineItem {
                part,
                reference,
                quantity: from.len() as u32,
                from,
                substitutes: Vec::new(),
            })
        })
        .collect()
}

pub fn unresolved_occurrences(
    occurrences: &[ObjectRef],
    of: &dyn Fn(&ObjectRef) -> Option<String>,
) -> Vec<ObjectRef> {
    occurrences
        .iter()
        .filter(|occurrence| of(occurrence).is_none())
        .cloned()
        .collect()
}

pub fn digest(bytes: &[u8]) -> String {
    lince_ailuros_package::read::sha256_hex(bytes)
}

pub fn leaked_path(text: &str) -> Option<String> {
    if let Some(found) = absolute_path_in(text) {
        return Some(found);
    }
    for component in text.split('/') {
        if component.starts_with('~') {
            return Some(component.to_owned());
        }
        let bytes = component.as_bytes();
        if bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes.len() == 2 || bytes[2] == b'\\')
        {
            return Some(component.to_owned());
        }
    }
    None
}
