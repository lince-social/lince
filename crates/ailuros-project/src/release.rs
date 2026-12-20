//! One manufacturing handoff: the parts, materials, tolerances, inspection, readback and
//! unresolved dependencies of exactly one inspected revision.
//!
//! **One coherent delivery, or none.** A delivery belongs to a single inspected revision. Every
//! generated file records the inputs and the producer it came from ([`Produced`]), so each output
//! traces back to the exact geometry, circuit and process it depends on, and [`Delivery::stage`]
//! refuses to stage anything whose inputs were read at another revision. A factory may need only
//! the selected outputs, which is why a workshop export carries manufacturing files alone and
//! **never replaces the editable project**: it is a `release/` subtree of derived members, not a
//! project.
//!
//! **Blocking is not failing.** [`Delivery::blocks`] returns reasons ([`Blocking`]) and never an
//! `Err`, because a blocked release must leave the project editable. A mirrored placement, a
//! missing review, a changed source, a foreign revision or a missing installation record stop
//! *publication*; they stop nothing else. After a blocked attempt the previously accepted delivery
//! is still there: [`restore`] returns it, and nothing in this module removes it.
//!
//! **Quantities come from occurrences.** [`resolve_quantities`] counts the occurrences that exist;
//! there is no API for a hand-typed quantity, because a typed number is a second description of
//! the design that nothing checks. An occurrence whose part cannot be resolved is not folded into
//! another line: [`unresolved_occurrences`] keeps an unpopulated position visible.
//!
//! **Planning is not posting.** [`Delivery::planned`] states an intent and nothing more. This
//! module holds no inventory handle **by construction**: it does not depend on `lince-store`, so
//! it cannot touch a stock posting even by mistake, and simulating or previewing a delivery leaves
//! stock unchanged. [`confirmed`] filters a caller's movements down to the confirmed ones, which
//! are the only ones a caller should post.
//!
//! **Readback is an independent verdict.** Counting the fields a delivery declares proves nothing
//! about the board: *net assignments alone cannot prove physical continuity*. So
//! [`ReadbackResult`] carries an independently reconstructed [`Geometry`] — connected copper
//! islands, transformed pad centres, face orientation and drill spans — and
//! [`check_readback`] compares those, not the summaries. Two deliberate faults must both fail even
//! when the summaries still match: a footprint reflected across the horizontal axis through its
//! **unchanged origin**, and a copper path broken **without changing its net attributes**.
//!
//! **One frame, no raw angles.** A manufacturing export may reverse y relative to the board frame
//! of stage 11, and a mirrored footprint can carry a 180° rotation in the file. Equating raw
//! angles across formats reverses a footprint silently, so [`Geometry`] holds no angle at all:
//! it holds transformed pad centres and an explicit face, compared in one frame
//! ([`Geometry::in_board_frame`]). Both faces can report the same plated contact, so an island is
//! a set of `refDes.pin` contacts and each component pin is counted once per net.
//!
//! **Nothing here parses a manufacturing file.** The independent reconstruction belongs to the
//! ECAD reader; it arrives through the [`Reader`] seam, exactly as job dispatch arrives through
//! [`crate::jobs::Jobs`], so this module stays testable headless and a delivery can be inspected
//! with no reader installed at all. [`Ipc2581`] is the shipped implementation: it delegates to
//! `lince_ecad::fabrication_review::readback_ipc2581`, whose bounded XML reader owns the parsing,
//! and translates its reconstruction into the verdict compared here.
//!
//! **A substitution and an exchange are different events.** A design substitution produces a new
//! release and blocks this one ([`Blocking::Substitution`]). Exchanging two approved units of the
//! same revision updates the installation history and blocks nothing ([`UnitChange::Exchange`]).

pub mod kit;
pub mod sheet;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use sha2::{Digest, Sha256};

use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::path::PackagePath;
use lince_ailuros_package::write::Member;
use lince_ecad::fabrication_review::{ReadLimits, Readback, readback_ipc2581};

use crate::check::{Finding, Severity};
use crate::dependencies::{Blocked, Obligation, Purpose, Review, absolute_path_in, privacy::public_text};
use crate::objects::{ObjectRef, Quantity};
use crate::{Error, RevisionId};

/// The one directory a delivery is staged under. Nothing outside it is part of a delivery.
pub const DIRECTORY: &str = "release/";

/// The largest difference between two reconstructed pad centres that still counts as the same
/// position, in millimetres. One micrometre is below any board process tolerance, so a difference
/// above it is a real displacement and not a rounding of the exported coordinate.
pub const POSITION_TOLERANCE_MM: f64 = 0.001;

/// The largest difference between two reconstructed drill diameters that still counts as the same
/// drill, in millimetres.
pub const DIAMETER_TOLERANCE_MM: f64 = 0.001;

/// Which face of the board a placement or pad sits on.
///
/// The face is recorded explicitly because it cannot be recovered from an angle: a mirrored
/// transform and a 180° rotation are different facts that an exported angle collapses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// The component face, `F.Cu` in the KiCad sources.
    Top,
    /// The solder face, `B.Cu` in the KiCad sources.
    Bottom,
}

impl Side {
    /// The lowercase id used in findings and blocking reasons.
    pub fn id(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }

    /// The copper layer this face is named by in the KiCad sources and the IPC export.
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

/// Which coordinate frame a reconstruction's positions are expressed in.
///
/// The board frame is the one stage 11 uses. A manufacturing export may reverse y relative to it,
/// so a reconstruction states which frame it is in and [`Geometry::in_board_frame`] brings it to
/// one frame before anything is compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// The board frame of stage 11, which the accepted layout and `board_frames` use.
    Board,
    /// The manufacturing export frame, whose y axis runs the other way.
    Export,
}

/// What is being handed over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeliveryKind {
    /// A bare printed board from the accepted layout.
    Board,
    /// A fabricated mechanical part or mount.
    Mount,
    /// A complete kit: parts, fasteners, cables, consumables and spares.
    Kit,
    /// A unit delivered with firmware already installed.
    ProgrammedUnit,
    /// Dimensioned views, sections and inspection instructions alone.
    Drawing,
}

impl DeliveryKind {
    /// The lowercase id used in previews and findings.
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

/// Why a generated file must not travel in a shared copy.
///
/// Stage 19 names the first two outright: exclude private credentials and provisioning state. The
/// third is the Openness rule that confidential terms never leave with the inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sensitive {
    /// A key, token or password of the author's installation.
    Credential,
    /// Per-unit provisioning state: serial assignment, fuses, keys written at manufacture.
    ProvisioningState,
    /// Terms a supplier agreement forbids passing on.
    ConfidentialTerms,
}

impl Sensitive {
    /// The lowercase id used in exclusion reasons.
    pub fn id(self) -> &'static str {
        match self {
            Sensitive::Credential => "credential",
            Sensitive::ProvisioningState => "provisioning-state",
            Sensitive::ConfidentialTerms => "confidential-terms",
        }
    }

    /// Why it must stay behind, in a builder's words.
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

/// A generated file with the exact inputs and producer it came from, so every output traces back
/// to the geometry, circuit and process it depends on.
///
/// `at` is the revision its inputs were read at. It exists because an [`ObjectRef`] names an
/// object, not a moment: without it a delivery could mix one revision's copper with another's
/// drill file and still look coherent. [`Delivery::stage`] refuses any entry whose `at` is not the
/// delivery's own revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Produced {
    /// How these bytes arose. A delivery output is generated, so staging admits
    /// [`Role::Derived`] only and names a wrongly-marked entry rather than rewriting it.
    pub role: Role,
    /// The exact bytes of the file.
    pub bytes: Vec<u8>,
    /// The geometry, circuit and process this output was produced from.
    pub inputs: Vec<ObjectRef>,
    /// The producing tool and version, as the manifest records it.
    pub producer: String,
    /// Lowercase hexadecimal SHA-256 over `bytes`.
    pub sha256: String,
    /// The revision `inputs` were read at.
    pub at: RevisionId,
    /// The dependency inventory items this output includes or relies on.
    pub depends: Vec<String>,
    /// Why this output must not travel in a shared copy, when it must not.
    pub sensitive: Option<Sensitive>,
    /// The units, origin and process assumptions it was produced under. An output that states
    /// none is not bound to them and blocks publication ([`Blocking::Unbound`]).
    pub basis: Option<Basis>,
}

/// What an output's numbers mean (19, "Bind every output to the input revisions, units, origins,
/// process assumptions and tool versions"): the revision, inputs and tool are on [`Produced`]
/// already; these are the rest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Basis {
    /// The units its coordinates and sizes are in: `mm`.
    pub units: String,
    /// Where its coordinates are measured from and which way they run.
    pub origin: String,
    /// The process assumptions it was made for: the stack, the tolerance class, the profile.
    pub process: String,
}

impl Basis {
    /// A basis; each part must be stated.
    pub fn new(units: &str, origin: &str, process: &str) -> Basis {
        Basis {
            units: units.to_owned(),
            origin: origin.to_owned(),
            process: process.to_owned(),
        }
    }

    /// Whether every part is stated.
    pub fn stated(&self) -> bool {
        [&self.units, &self.origin, &self.process]
            .iter()
            .all(|part| !part.trim().is_empty())
    }

    /// The basis in a builder's words.
    pub fn text(&self) -> String {
        format!("{} · origin {} · process {}", self.units, self.origin, self.process)
    }
}

/// A departure from a limit or a requirement that a named person approved for this delivery
/// (19, "Include approved exceptions and inspection instructions"). It travels with the set and
/// blocks nothing: it is the reason something that would otherwise be questioned is accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exception {
    /// What departs: the feature, limit or check.
    pub what: String,
    /// Who approved it. Never an account or a credential: a name.
    pub approved_by: String,
    /// Why it is acceptable.
    pub reason: String,
}

impl Exception {
    /// The exception in a builder's words.
    pub fn text(&self) -> String {
        format!("{} — approved by {}: {}", self.what, self.approved_by, self.reason)
    }
}

impl Produced {
    /// A derived output whose digest is computed from its own bytes, so the two can never
    /// disagree.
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

    /// The same output, bound to the units, origin and process assumptions it was made under.
    pub fn based_on(mut self, basis: Basis) -> Produced {
        self.basis = Some(basis);
        self
    }

    /// The same output, declared to rely on these dependency inventory items.
    pub fn depending_on(mut self, items: &[&str]) -> Produced {
        self.depends = items.iter().map(|item| (*item).to_owned()).collect();
        self.depends.sort();
        self.depends.dedup();
        self
    }

    /// The same output, marked as something a shared copy must exclude.
    pub fn restricted(mut self, why: Sensitive) -> Produced {
        self.sensitive = Some(why);
        self
    }

    /// The input paths this output declares in the manifest, in the order given.
    ///
    /// An input that names no package path — a pad, a placement, a physical unit — stays in
    /// [`Produced::inputs`] for traceability and is not a manifest input, because a manifest input
    /// is a path.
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

/// A quantity resolved from occurrences, not typed by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct LineItem {
    /// The design-level object every occurrence in this line instantiates.
    pub part: ObjectRef,
    /// The part identity the resolver reported for every occurrence in this line. This is the
    /// authoritative identity of the line; [`LineItem::part`] is the handle a view frames.
    pub reference: String,
    /// How many occurrences there are. Never typed: always `from.len()`.
    pub quantity: u32,
    /// The occurrences this count came from, all of them retained.
    pub from: Vec<ObjectRef>,
    /// Approved alternatives for this line.
    pub substitutes: Vec<ObjectRef>,
}

impl LineItem {
    /// Record an approved alternative, ignoring one already recorded.
    pub fn add_substitute(&mut self, object: ObjectRef) {
        if !self.substitutes.contains(&object) {
            self.substitutes.push(object);
        }
    }
}

/// A material assignment this delivery depends on, at the revision it was assigned at.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialUse {
    /// The region the material is assigned to.
    pub region: ObjectRef,
    /// The material identity, as `materials/` records it.
    pub material: String,
    /// The property-set revision the assignment was made against.
    pub revision: String,
    /// The finish the part is delivered in: the treatment of the lot the revision is linked to
    /// (06), `none` for untreated stock; `None` when the revision links no grade.
    pub finish: Option<String>,
}

/// One dimension with its nominal value and its limits, in one unit.
#[derive(Clone, Debug, PartialEq)]
pub struct ToleranceNote {
    /// The feature the dimension is of.
    pub feature: ObjectRef,
    /// The nominal value with its unit.
    pub nominal: Quantity,
    /// The lower and upper limits, in the nominal's unit and in that order.
    pub limits: (Quantity, Quantity),
}

impl ToleranceNote {
    /// Build a note, refusing limits in a different unit from the nominal, inverted limits, or a
    /// nominal outside them. Each refusal names the feature.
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

    /// Whether a measured value in the nominal's unit lies within the limits.
    pub fn admits(&self, value: f64) -> bool {
        value >= self.limits.0.value && value <= self.limits.1.value
    }
}

/// One inspection step the recipient performs, with how it is judged.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectionStep {
    /// The stable id of the step, which a finding and a blocking reason both name.
    pub id: String,
    /// What is inspected.
    pub what: String,
    /// How it is measured.
    pub method: String,
    /// The limit the measurement is judged against.
    pub acceptance: String,
    /// The recorded observation supporting the step; `None` while the step has not been run.
    pub evidence: Option<ObjectRef>,
}

/// One placement as the delivery states it, against the accepted layout.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementCheck {
    /// The reference designator, as the delivery labels it.
    pub reference: String,
    /// Which face it sits on.
    pub side: Side,
    /// Whether the delivery's transform reflects the footprint relative to the accepted layout.
    /// A reflection through an unchanged origin leaves the origin, the counts and the net
    /// attributes alone and still builds a reversed part, so it is recorded on its own.
    pub mirrored: bool,
}

/// One source the delivery was inspected against, and what it holds now.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceCheck {
    /// The source path inside the package.
    pub path: PackagePath,
    /// The digest at the moment of inspection.
    pub inspected: String,
    /// The digest the project holds now.
    pub found: String,
}

impl SourceCheck {
    /// Whether the source moved since it was inspected.
    pub fn changed(&self) -> bool {
        self.inspected != self.found
    }
}

/// The firmware a programmed unit carries, and where it was installed.
#[derive(Clone, Debug, PartialEq)]
pub struct Firmware {
    /// The built image, by its stable identity.
    pub artifact: ObjectRef,
    /// The board profile and target triple it was built for.
    pub target: String,
    /// Lowercase hexadecimal SHA-256 over the image bytes.
    pub sha256: String,
    /// The installation record; `None` while nothing has been written to a unit.
    pub installed: Option<Installation>,
}

/// One recorded installation of an image onto a physical unit.
#[derive(Clone, Debug, PartialEq)]
pub struct Installation {
    /// The serialized physical unit the image was written to.
    pub unit: ObjectRef,
    /// When it was written, as the recorder wrote it.
    pub at: String,
    /// Who recorded it.
    pub by: String,
}

/// A change to what was delivered after the delivery was accepted.
///
/// The two cases are not the same event and must never collapse: a design substitution produces a
/// new release, while exchanging two approved units of the same revision updates the installation
/// history and leaves the release standing.
#[derive(Clone, Debug, PartialEq)]
pub enum UnitChange {
    /// A different part or design took the place of the accepted one.
    Substitution {
        /// The reference designator or feature whose part changed.
        reference: String,
        /// The accepted part.
        from: ObjectRef,
        /// What was put in its place.
        to: ObjectRef,
    },
    /// Two approved units of the same revision changed places.
    Exchange {
        /// The position the units occupy.
        reference: String,
        /// The unit taken out.
        removed: ObjectRef,
        /// The unit put in.
        installed: ObjectRef,
        /// The revision both units were built to.
        revision: RevisionId,
    },
}

/// The data a mechanical drawing view consumes: sheets, views, dimensions and notes.
///
/// It depends on nothing that draws. The view in the interface reads this and renders it; nothing
/// here knows that a view exists.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    /// The sheet identity.
    pub sheet: String,
    /// The views on it, by name: a section, an assembly view, a reverse service sequence.
    pub views: Vec<String>,
    /// The dimensions called out, with their limits.
    pub dimensions: Vec<ToleranceNote>,
    /// Material, finish, process and inspection notes.
    pub notes: Vec<String>,
}

/// One connected copper island: the `refDes.pin` contacts a continuous copper path joins.
///
/// A set, so a contact reported on both faces of the same plated hole is counted once, and so two
/// reconstructions can be compared without depending on the order either reader walked.
pub type Island = BTreeSet<String>;

/// A pad centre in one frame, with the face it sits on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PadCentre {
    /// Position along x, in millimetres.
    pub x_mm: f64,
    /// Position along y, in millimetres, in the frame the reconstruction declares.
    pub y_mm: f64,
    /// Which face the pad is on.
    pub side: Side,
}

/// One drill, by the span it crosses rather than by an angle or a layer index.
#[derive(Clone, Debug, PartialEq)]
pub struct Drill {
    /// The layer the drill starts at.
    pub from_layer: String,
    /// The layer it ends at.
    pub to_layer: String,
    /// Finished diameter, in millimetres.
    pub diameter_mm: f64,
    /// Whether the barrel is plated. A plated component hole and a via are both plated and are
    /// still counted apart, because one takes a lead and the other does not.
    pub plated: bool,
}

/// What an independent reader reconstructed from a delivery's own bytes.
///
/// Holds no angle: a mirrored transform with a 180° rotation and an upright footprint can carry
/// the same raw angle in different formats, so handedness is carried by
/// [`PadCentre::side`] and by where the pad centres actually landed.
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    /// The frame `pads` are expressed in.
    pub frame: Frame,
    /// Connected copper islands, reconstructed from copper and not from net attributes.
    pub islands: BTreeSet<Island>,
    /// Transformed pad centres, keyed `refDes.pin`.
    pub pads: BTreeMap<String, PadCentre>,
    /// Drill spans, sorted by layer span and diameter.
    pub drills: Vec<Drill>,
}

impl Geometry {
    /// An empty reconstruction in the board frame, for a delivery with no copper.
    pub fn empty() -> Geometry {
        Geometry {
            frame: Frame::Board,
            islands: BTreeSet::new(),
            pads: BTreeMap::new(),
            drills: Vec::new(),
        }
    }

    /// The same reconstruction in the board frame of stage 11.
    ///
    /// An export frame reverses y, so bringing both reconstructions here before comparing is what
    /// makes a displaced pad a displacement rather than an axis convention.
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

    /// Build one island from `refDes.pin` contacts, dropping a contact reported twice.
    pub fn island(contacts: &[&str]) -> Island {
        contacts
            .iter()
            .map(|contact| (*contact).to_owned())
            .collect()
    }
}

/// The counts and geometry a readback reports, and the mismatches the reader itself found.
///
/// The four counts are the summaries a delivery declares. They are kept because `workshop_delivery`
/// states them exactly — three placements, three plated component holes, one via, three connected
/// groups — and they are not the verdict: [`Geometry`] is.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadbackResult {
    /// Component placements read back.
    pub placements: usize,
    /// Plated holes that take a component lead.
    pub component_holes: usize,
    /// Plated holes that join copper without taking a lead.
    pub vias: usize,
    /// Connected groups as the delivery's own net attributes declare them.
    pub groups: usize,
    /// The independent reconstruction the verdict rests on.
    pub geometry: Geometry,
    /// Differences the reader itself reported while reading.
    pub mismatches: Vec<Finding>,
}

impl ReadbackResult {
    /// A result with the four summaries and no reconstruction yet.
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

    /// Every plated hole, component holes and vias together. A delivery's drill file reports the
    /// total; the two kinds are still counted apart.
    pub fn plated_holes(&self) -> usize {
        self.component_holes + self.vias
    }
}

/// The independent reader that reconstructs a delivery's geometry from its own bytes.
///
/// This module parses no manufacturing file. The ECAD crate owns the bounded IPC-2581 reader and
/// implements this; the session injects it, exactly as it injects [`crate::jobs::Jobs`], so a
/// delivery stays inspectable with no reader installed and the verdict stays independent of the
/// code that wrote the file.
pub trait Reader {
    /// Reconstruct placements, copper islands, pad centres and drill spans from `bytes`.
    fn reconstruct(&self, bytes: &[u8]) -> Result<ReadbackResult, Error>;
}

/// Read one delivery file back through an injected reader.
///
/// Reports [`Error::Unavailable`] when no reader is installed, because an unperformed readback is a
/// missing capability and never a passing one.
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

/// The independent IPC-2581 revision C reader of `lince-ecad`, as a [`Reader`].
///
/// This module parses nothing: `lince_ecad::fabrication_review::readback_ipc2581` reconstructs the
/// copper islands, the transformed pad centres, the faces and the drill spans under its own bounded
/// XML reader, and this translates that reconstruction into the verdict
/// [`check_readback`] compares. The reader reports the delivery's own coordinates, and an IPC
/// export reverses y relative to the board frame of stage 11, so the result is declared
/// [`Frame::Export`] and brought to one frame before anything is compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ipc2581 {
    /// The bounds the delivered document is read under.
    pub limits: ReadLimits,
    /// How many copper layers the accepted stack has, so the outermost two are the faces.
    pub copper_layers: usize,
}

impl Ipc2581 {
    /// The reader at its default bounds, for the two-layer board of the divider example.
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

/// Translate one ECAD reconstruction into the verdict this module compares.
///
/// `groups` is what the delivery's net attributes claim and [`Geometry::islands`] is what its
/// copper actually joins, kept apart because net assignments cannot prove physical continuity. A
/// land reported on an inner copper layer is not a face of the stack, so it is reported as a
/// mismatch rather than silently assigned to one.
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
    // Where each component is mounted, from the delivery's own placements.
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
        // A plated through land stands at one centre on both faces. Its face is the one its
        // component is mounted on: the side the release compares for mirroring.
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

/// Nanometres as millimetres. The delivery states an exact decimal; this is the same number.
pub fn millimetres(nanometres: i64) -> f64 {
    nanometres as f64 / 1_000_000.0
}

/// Compare an expected readback with an observed one, as an independent verdict.
///
/// The summaries are compared first, and then the reconstruction, in one frame. The reconstruction
/// is what decides: a footprint reflected through its unchanged origin leaves every summary and
/// every net attribute alone and moves its pad centres, and a copper path broken without changing
/// its net attributes leaves the declared group count alone and splits an island. Both are
/// reported here. A declared group count that disagrees with the reconstructed island count is
/// itself a finding, because net assignments alone cannot prove physical continuity.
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

/// Compare drill spans, reporting a span the delivery lacks and one it invents.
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

/// Whether two drills are the same span, diameter and plating within [`DIAMETER_TOLERANCE_MM`].
fn same_drill(a: &Drill, b: &Drill) -> bool {
    a.from_layer == b.from_layer
        && a.to_layer == b.to_layer
        && a.plated == b.plated
        && (a.diameter_mm - b.diameter_mm).abs() <= DIAMETER_TOLERANCE_MM
}

/// The contacts of one island, comma separated, for a finding's text.
fn join(island: &Island) -> String {
    island.iter().cloned().collect::<Vec<_>>().join(", ")
}

/// Why publication is blocked. Editing stays available in every case.
#[derive(Clone, Debug, PartialEq)]
pub enum Blocking {
    /// An inspection step has no recorded observation, or a required record is absent.
    MissingCheck {
        /// The step or record id.
        id: String,
        /// What it would have established.
        what: String,
    },
    /// A source moved since the delivery was inspected.
    ChangedSource {
        /// The source path.
        path: String,
        /// The digest at inspection.
        inspected: String,
        /// The digest now.
        found: String,
    },
    /// A placement is reflected relative to the accepted layout.
    MirroredPlacement {
        /// The reference designator.
        reference: String,
        /// The face it sits on.
        side: &'static str,
    },
    /// A dependency this delivery includes or relies on has no entry in the review at all.
    MissingReview {
        /// The inventory item id.
        item: String,
    },
    /// An output was produced from inputs read at another revision.
    ForeignRevision {
        /// The output path, or [`DIRECTORY`] when the whole delivery names another revision.
        path: String,
        /// The revision its inputs were read at.
        revision: RevisionId,
    },
    /// A design substitution took the place of the accepted part, which produces a new release.
    /// Exchanging two approved units of the same revision is not this.
    Substitution {
        /// The reference designator or feature whose part changed.
        reference: String,
        /// The accepted part it replaced.
        replaces: String,
    },
    /// The Openness review blocks the release, naming the operation and the dependency.
    Unresolved(Blocked),
    /// An output states no units, origin or process assumptions, so a recipient cannot tell what
    /// its numbers mean.
    Unbound {
        /// The output path.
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

/// One delivery a builder accepted, by the revision and digest it was accepted at.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Accepted {
    /// The revision the delivery belonged to.
    pub revision: RevisionId,
    /// The digest of the staged set.
    pub digest: String,
    /// When it was accepted, as the recorder wrote it.
    pub at: String,
}

/// The last accepted delivery for one revision.
///
/// A blocked attempt removes nothing, so this still answers after one: the recipient keeps the
/// delivery that was accepted while the project stays editable. `history` is time ordered; ties on
/// [`Accepted::at`] resolve to the later entry in it.
pub fn restore<'a>(history: &'a [Accepted], at: &RevisionId) -> Option<&'a Accepted> {
    history
        .iter()
        .filter(|accepted| accepted.revision == *at)
        .max_by(|a, b| a.at.cmp(&b.at))
}

/// The last accepted delivery of any revision, for a recipient who asks what they hold.
pub fn last_accepted(history: &[Accepted]) -> Option<&Accepted> {
    history.iter().max_by(|a, b| a.at.cmp(&b.at))
}

/// A quantity this delivery intends to consume. Intent only: nothing here posts it.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    /// The part the intent is about.
    pub part: ObjectRef,
    /// How many, resolved from occurrences.
    pub quantity: u32,
}

/// One stock movement a caller proposes, and whether it was confirmed.
///
/// `quantity` is signed: negative consumes, positive returns recovered stock.
#[derive(Clone, Debug, PartialEq)]
pub struct Movement {
    /// The part the movement is about.
    pub part: ObjectRef,
    /// The signed change.
    pub quantity: i32,
    /// Whether a builder confirmed it actually happened.
    pub confirmed: bool,
}

/// The movements a caller may post: the confirmed ones, in the order given.
///
/// Feed only confirmed stock movements. A plan, a preview and a simulation all leave stock
/// unchanged, and this is the only filter between them and a posting.
pub fn confirmed(movements: &[Movement]) -> Vec<Movement> {
    movements
        .iter()
        .filter(|movement| movement.confirmed)
        .cloned()
        .collect()
}

/// What a recipient is shown before anything is written.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview2 {
    /// Each output with its role and its producer, in path order.
    pub files: Vec<(PackagePath, Role, String)>,
    /// How many parts lines the delivery carries.
    pub parts: usize,
    /// How many dependencies are still unresolved.
    pub unresolved: usize,
    /// What the preview already knows must not travel, each with its reason.
    pub excluded: Vec<String>,
}

/// What a shared copy carries, what it leaves behind and what it must say.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared2 {
    /// The outputs that may travel, in path order.
    pub included: Vec<PackagePath>,
    /// The outputs that must not, each with its reason.
    pub excluded: Vec<(PackagePath, String)>,
    /// Derived outputs that survive but depended on something excluded, so a recipient is told
    /// which one to review rather than discovering it.
    pub needs_review: Vec<PackagePath>,
    /// The notices that must travel with what does ship.
    pub notices: Vec<Obligation>,
    /// Entries and notices refused outright for carrying a local path, each naming what leaked.
    pub refused: Vec<String>,
}

/// One manufacturing handoff: the parts list, materials, tolerances, inspection steps, readback and
/// unresolved dependencies of exactly one revision. A workshop export may contain only
/// manufacturing files; it never replaces the editable project.
#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    /// The one revision this delivery belongs to.
    pub revision: RevisionId,
    /// What is being handed over.
    pub kind: DeliveryKind,
    /// The generated outputs, keyed by their path under [`DIRECTORY`].
    pub files: BTreeMap<PackagePath, Produced>,
    /// The parts list, resolved from occurrences.
    pub parts: Vec<LineItem>,
    /// The material assignments it depends on.
    pub materials: Vec<MaterialUse>,
    /// The dimensions called out, with their limits.
    pub tolerances: Vec<ToleranceNote>,
    /// The inspection steps the recipient performs.
    pub inspection: Vec<InspectionStep>,
    /// The independent readback verdict; `None` while none has been performed.
    pub readback: Option<ReadbackResult>,
    /// The dependency review's own blocks, as it reported them.
    pub unresolved: Vec<Blocked>,
    /// The placements the delivery states, against the accepted layout.
    pub placements: Vec<PlacementCheck>,
    /// The sources it was inspected against, and what they hold now.
    pub sources: Vec<SourceCheck>,
    /// The firmware a programmed unit carries.
    pub firmware: Option<Firmware>,
    /// Changes made to what was delivered after acceptance.
    pub changes: Vec<UnitChange>,
    /// The exceptions approved for this delivery, travelling with it ([`Delivery::approve`]).
    pub exceptions: Vec<Exception>,
}

impl Delivery {
    /// An empty delivery of one kind, for one revision.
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

    /// Record an approved exception. Refused unless it names what departs, who approved it and
    /// why; a local path, credential or confidential term in it is refused, because the exception
    /// travels with every copy of the set.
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

    /// Every dependency inventory item this delivery includes or relies on.
    pub fn depends(&self) -> BTreeSet<String> {
        self.files
            .values()
            .flat_map(|produced| produced.depends.iter().cloned())
            .collect()
    }

    /// The sources that moved since inspection.
    pub fn changed_sources(&self) -> Vec<&SourceCheck> {
        self.sources
            .iter()
            .filter(|source| source.changed())
            .collect()
    }

    /// Offer a recipient preview before writing any delivery.
    ///
    /// Nothing is written and nothing is posted: this is the whole delivery as a recipient would
    /// receive it, including what the preview already knows must stay behind. A shared copy
    /// applies the dependency review as well ([`Delivery::shareable`]).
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

    /// Stage one coherent set under `release/`.
    ///
    /// Refuses an output outside [`DIRECTORY`], an output that is not [`Role::Derived`], an output
    /// with no input path or no producer, and — the reason this returns a `Result` at all — any
    /// output whose inputs were read at another revision. Each refusal names the path, so a
    /// builder removes or regenerates exactly one file rather than guessing which revision the set
    /// came from.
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

    /// Why publication is blocked, if it is. Never an `Err`: a blocked release must leave the
    /// project editable, so this reports reasons and nothing else happens.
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

    /// Whether this delivery may be published against the inspected revision.
    pub fn publishable(&self, inspected: &RevisionId, review: &Review) -> bool {
        self.blocks(inspected, review).is_empty()
    }

    /// What a shared copy carries, what it leaves behind and what it must say.
    ///
    /// Excludes an output marked sensitive and an output relying on a dependency the review
    /// excludes, each with its reason; marks the derived data that depended on an excluded output
    /// for review; carries the notices that travel with what ships; and refuses outright any entry
    /// or notice carrying a local path, naming what leaked. The author's own copy is untouched:
    /// this reads the delivery and returns a plan.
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

    /// What this delivery intends to consume, resolved from occurrences.
    ///
    /// Intent only. This module holds no inventory handle: it does not depend on `lince-store`, so
    /// returning this changes no posting, and the caller decides what to post from
    /// [`confirmed`].
    pub fn planned(&self) -> Vec<Planned> {
        self.parts
            .iter()
            .map(|item| Planned {
                part: item.part.clone(),
                quantity: item.quantity,
            })
            .collect()
    }

    /// The exchanges recorded against this delivery, which update the installation history and
    /// block nothing.
    pub fn exchanges(&self) -> Vec<&UnitChange> {
        self.changes
            .iter()
            .filter(|change| matches!(change, UnitChange::Exchange { .. }))
            .collect()
    }

    /// The drawing data for one sheet: the delivery's dimensions and the acceptance limits of its
    /// inspection steps, as notes.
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

/// Resolve quantities from occurrences.
///
/// The count is how many occurrences exist, never a typed number: `of` answers which part an
/// occurrence is an occurrence of, the occurrences are grouped by that answer, and the quantity is
/// the size of the group with every occurrence retained in [`LineItem::from`]. Two occurrences of
/// one part give one line of quantity 2.
///
/// An occurrence `of` cannot resolve is left out rather than folded into a neighbouring line;
/// [`unresolved_occurrences`] lists those, so an unpopulated position stays visible.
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

/// The occurrences whose part `of` could not resolve, in the order given.
///
/// Keep unpopulated positions visible: a position with no part is a fact about the build, not an
/// absence to drop.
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

/// Lowercase hexadecimal SHA-256 over `bytes`, as the manifest records it.
pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The first local path in `text`, if there is one.
///
/// Extends [`absolute_path_in`] with the two forms a package-relative path can still carry: a
/// component that is or begins a home reference, and a drive-prefixed component. A component is
/// drive prefixed only when the colon is the whole of it or a backslash follows, so an ordinary
/// sentence that happens to start `A: ` is not mistaken for one.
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
