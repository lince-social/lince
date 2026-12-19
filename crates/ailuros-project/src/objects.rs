//! What a selection is: a durable reference to one object, and what resolving it answers.
//!
//! **A label, screen coordinate or array offset can never identify a part.** Every reference here
//! is built from identities the owning editor itself persists — a KiCad sheet instance path with a
//! symbol UUID and a pin number, a scene definition revision or placement slot, a serialized
//! physical unit, an occurrence and port pair, a package-relative source path, a stable experiment
//! id. None of those changes when a reference designator is renamed, a symbol is dragged or an
//! array is reordered, which is exactly why a renamed part keeps its contact and a recreated label
//! cannot inherit the old model. [`ObjectKey::is_identity`] states that invariant in code, and
//! [`ObjectRef::new`] enforces the other half of it by refusing an empty identity component: an
//! empty pin number or an empty serial is a display gap, not an identity.
//!
//! A reference is resolved *at a revision* ([`Resolved::revision`]). Resolution yields the kind of
//! thing it is, a readable value with its unit for the Inspector ([`Quantity`]) and the links it
//! has — including the links it *should* have and does not ([`Link::Missing`]), each with the
//! editor that would create it. Explaining a missing link is a result; inventing an identity to
//! fill it is not.
//!
//! A reference also names a discipline, and each discipline owns one directory in the portable
//! package ([`directory`]). That mapping is the whole bridge between a selection in a view and the
//! bytes a revision carries.
//!
//! A reference has one text form, written out here and never derived ([`ObjectRef::to_text`]).
//! The scene ids it carries are encoded on disk by `lince-journal` under a compatibility contract,
//! so a derived codec would be a second encoding of the same identities, free to drift from the
//! one the store reads; and a derived reader would admit the empty component and the nil id
//! [`ObjectRef::new`] refuses. [`ObjectRef::from_text`] builds through `new`, so a line of text
//! can carry nothing `new` would reject.

use std::fmt;

use lince_scene::Pid;
use lince_scene::ids::{RevisionId as SceneRevisionId, SlotId};

use crate::{Error, ProjectId, RevisionId};

/// A durable reference to one object of one project.
///
/// Build it with [`ObjectRef::new`] so that no component can be empty. The derived ordering is the
/// stable display order of a selection: by project, then by occurrence path, then by discipline,
/// then by key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectRef {
    /// The project this object belongs to.
    pub project: ProjectId,
    /// The occurrence path, when the object is inside a composition. Outermost slot first.
    pub occurrence: Vec<SlotId>,
    /// Which discipline's editor owns the key.
    pub discipline: Discipline,
    /// The persistent key within that discipline.
    pub key: ObjectKey,
}

/// The eleven disciplines, each owning exactly one directory of a version 1 package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Discipline {
    /// Lingua Records, acceptance conditions and the dependency inventory.
    Requirements,
    /// Native occurrences, joints, harnesses, limits and bindings.
    Assembly,
    /// Sketches, dimensions, ordered operations and imported base solids.
    Mechanical,
    /// Property sets, units, ranges and material assignments.
    Materials,
    /// The KiCad project, local libraries, sheets, optional board, stack and rules.
    Electronics,
    /// Board layouts, contact assignments and jumpers of the prototype.
    Bench,
    /// Rust sources, Cargo inputs, pinned toolchain, board profiles and pin bindings.
    Firmware,
    /// SystemVerilog, testbenches and constraints.
    Logic,
    /// Models, stimuli, probes, solver settings and references.
    Experiments,
    /// Observations, instrument conditions, run records and traces.
    Evidence,
    /// The selected generated delivery, drawings and inspection instructions.
    Release,
}

/// Every discipline, in declaration order.
pub const DISCIPLINES: [Discipline; 11] = [
    Discipline::Requirements,
    Discipline::Assembly,
    Discipline::Mechanical,
    Discipline::Materials,
    Discipline::Electronics,
    Discipline::Bench,
    Discipline::Firmware,
    Discipline::Logic,
    Discipline::Experiments,
    Discipline::Evidence,
    Discipline::Release,
];

/// The package directory this discipline's sources live under, with its trailing `/`.
///
/// These are the eleven directories version 1 names. A directory alone cannot decide a file's
/// role — a supplier STEP under `mechanical/` is a source and a generated STEP is derived — but it
/// does decide which editor owns the bytes, which is what a selection needs.
pub fn directory(d: Discipline) -> &'static str {
    match d {
        Discipline::Requirements => "requirements/",
        Discipline::Assembly => "assembly/",
        Discipline::Mechanical => "mechanical/",
        Discipline::Materials => "materials/",
        Discipline::Electronics => "electronics/",
        Discipline::Bench => "bench/",
        Discipline::Firmware => "firmware/",
        Discipline::Logic => "logic/",
        Discipline::Experiments => "experiments/",
        Discipline::Evidence => "evidence/",
        Discipline::Release => "release/",
    }
}

/// The discipline that owns `path`, by its leading directory; `None` for a path at the root or
/// under a directory version 1 does not name.
pub fn discipline_of(path: &str) -> Option<Discipline> {
    DISCIPLINES
        .into_iter()
        .find(|d| path.starts_with(directory(*d)))
}

impl Discipline {
    /// The lowercase id used in reports and capability names.
    pub fn id(self) -> &'static str {
        directory(self).trim_end_matches('/')
    }

    /// The discipline that id names; `None` for anything but the eleven.
    ///
    /// The inverse of [`Discipline::id`], so a text form reads back exactly what it wrote and an
    /// unknown name is refused rather than mapped onto a neighbouring discipline.
    pub fn from_id(id: &str) -> Option<Discipline> {
        DISCIPLINES.into_iter().find(|d| d.id() == id)
    }
}

impl fmt::Display for Discipline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// The persistent key within a discipline. Each variant is the identity that discipline's own
/// editor owns; none of them is a display name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ObjectKey {
    /// KiCad sheet instance path plus the symbol UUID and pin number.
    SheetPin {
        /// The sheet instance path, `/` separated UUIDs as KiCad writes it.
        sheet_path: String,
        /// The symbol's stable UUID.
        symbol: String,
        /// The pin number as the symbol declares it.
        pin: String,
    },
    /// A KiCad footprint placement and one of its pads.
    BoardPad {
        /// The board member path.
        board: String,
        /// The footprint's stable UUID.
        footprint: String,
        /// The pad number as the footprint declares it.
        pad: String,
    },
    /// A protoboard contact by its layout hole name.
    Contact {
        /// The hole name in `bench/layout.json`.
        hole: String,
    },
    /// A bench jumper or cable, a conductor between two contacts, by the part reference its two
    /// rows of the contact table use.
    Conductor {
        /// The jumper's part reference in `bench/layout.json`.
        part: String,
    },
    /// One routed copper item of a board, a track or a via, by the identity its board stores.
    Copper {
        /// The board member path.
        board: String,
        /// The copper item's stable UUID.
        uuid: String,
    },
    /// A scene definition revision.
    Definition(SceneRevisionId),
    /// A scene placement slot.
    Placement(SlotId),
    /// A distinct physical unit, serialized. Two identical pods share a design and keep separate
    /// wear and calibration histories.
    Unit {
        /// The serial of the actual article.
        serial: String,
    },
    /// An occurrence port: the cross-editor terminal identity of 02.
    Port {
        /// The occurrence, by its stable binding id.
        occurrence: String,
        /// The port on that occurrence.
        port: String,
    },
    /// A named source file inside the package.
    Source {
        /// The package-relative path.
        path: String,
    },
    /// An experiment recipe by its stable id.
    Experiment {
        /// The recipe id in `experiments/`.
        id: String,
    },
    /// One saved result, bound to the read set that produced it.
    Result {
        /// The experiment that produced it.
        experiment: String,
        /// The digest of the frozen read set it ran against.
        digest: String,
    },
    /// A dependency inventory item.
    Dependency {
        /// The item id in `requirements/dependencies.json`.
        id: String,
    },
    /// A requirement and its acceptance criterion.
    Criterion {
        /// The requirement id.
        requirement: String,
        /// The criterion within it.
        criterion: String,
    },
}

impl ObjectKey {
    /// Always true: every variant of this enum is an identity its editor persists.
    ///
    /// A label, screen coordinate or array offset cannot identify a part, so none of them appears
    /// here and none ever may. The method exists so that a caller which believes it holds an
    /// identity can say so in a test instead of in a comment, and so that adding a variant that is
    /// really a display name becomes a visible lie rather than a silent one.
    pub fn is_identity(&self) -> bool {
        true
    }

    /// The kind of thing this key names, for [`Resolved::kind`] and for reports.
    pub fn kind(&self) -> &'static str {
        match self {
            ObjectKey::SheetPin { .. } => "sheet-pin",
            ObjectKey::BoardPad { .. } => "board-pad",
            ObjectKey::Contact { .. } => "contact",
            ObjectKey::Conductor { .. } => "conductor",
            ObjectKey::Copper { .. } => "copper",
            ObjectKey::Definition(_) => "definition",
            ObjectKey::Placement(_) => "placement",
            ObjectKey::Unit { .. } => "unit",
            ObjectKey::Port { .. } => "port",
            ObjectKey::Source { .. } => "source",
            ObjectKey::Experiment { .. } => "experiment",
            ObjectKey::Result { .. } => "result",
            ObjectKey::Dependency { .. } => "dependency",
            ObjectKey::Criterion { .. } => "criterion",
        }
    }

    /// The identity components as `(field name, value)` pairs, in declaration order.
    ///
    /// [`ObjectRef::new`] checks each one is non-empty; a report quotes them to say which part of
    /// an identity was missing.
    pub fn components(&self) -> Vec<(&'static str, String)> {
        match self {
            ObjectKey::SheetPin {
                sheet_path,
                symbol,
                pin,
            } => vec![
                ("sheet_path", sheet_path.clone()),
                ("symbol", symbol.clone()),
                ("pin", pin.clone()),
            ],
            ObjectKey::BoardPad {
                board,
                footprint,
                pad,
            } => vec![
                ("board", board.clone()),
                ("footprint", footprint.clone()),
                ("pad", pad.clone()),
            ],
            ObjectKey::Contact { hole } => vec![("hole", hole.clone())],
            ObjectKey::Conductor { part } => vec![("part", part.clone())],
            ObjectKey::Copper { board, uuid } => {
                vec![("board", board.clone()), ("uuid", uuid.clone())]
            }
            ObjectKey::Definition(revision) => vec![("definition", revision.to_string())],
            ObjectKey::Placement(slot) => vec![("placement", slot.to_string())],
            ObjectKey::Unit { serial } => vec![("serial", serial.clone())],
            ObjectKey::Port { occurrence, port } => {
                vec![("occurrence", occurrence.clone()), ("port", port.clone())]
            }
            ObjectKey::Source { path } => vec![("path", path.clone())],
            ObjectKey::Experiment { id } => vec![("id", id.clone())],
            ObjectKey::Result { experiment, digest } => vec![
                ("experiment", experiment.clone()),
                ("digest", digest.clone()),
            ],
            ObjectKey::Dependency { id } => vec![("id", id.clone())],
            ObjectKey::Criterion {
                requirement,
                criterion,
            } => vec![
                ("requirement", requirement.clone()),
                ("criterion", criterion.clone()),
            ],
        }
    }

    /// The scene identity this key carries, when it carries one, so a nil id can be refused.
    fn nil_component(&self) -> Option<&'static str> {
        match self {
            ObjectKey::Definition(revision) if revision.is_nil() => Some("definition"),
            ObjectKey::Placement(slot) if slot.is_nil() => Some("placement"),
            _ => None,
        }
    }
}

impl fmt::Display for ObjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind())?;
        let mut first = true;
        for (_, value) in self.components() {
            f.write_str(if first { "(" } else { ", " })?;
            first = false;
            f.write_str(&value)?;
        }
        if !first {
            f.write_str(")")?;
        }
        Ok(())
    }
}

impl ObjectRef {
    /// Build a reference, refusing an empty project, a nil occurrence slot, a nil scene id and any
    /// empty identity component.
    ///
    /// An empty component is the way a display name sneaks in: a pin with no number, a unit with
    /// no serial or a source with no path is something the view could not identify, and accepting
    /// it would make two different objects compare equal.
    pub fn new(
        project: ProjectId,
        occurrence: Vec<SlotId>,
        discipline: Discipline,
        key: ObjectKey,
    ) -> Result<ObjectRef, Error> {
        if project.0.trim().is_empty() {
            return Err(Error::Refused("the project identity is empty".to_owned()));
        }
        if let Some(index) = occurrence.iter().position(|slot| slot.is_nil()) {
            return Err(Error::Refused(format!(
                "occurrence slot {index} of the path is nil"
            )));
        }
        if let Some(field) = key.nil_component() {
            return Err(Error::Refused(format!(
                "the {field} identity of a {} reference is nil",
                key.kind()
            )));
        }
        for (field, value) in key.components() {
            if value.trim().is_empty() {
                return Err(Error::Refused(format!(
                    "the {field} of a {} reference is empty; a label, screen coordinate or array \
                     offset cannot identify a part",
                    key.kind()
                )));
            }
        }
        Ok(ObjectRef {
            project,
            occurrence,
            discipline,
            key,
        })
    }

    /// A reference to a package source file, which is how most checks and jobs name their inputs.
    ///
    /// The discipline comes from the path's leading directory; a path outside the eleven
    /// directories is refused, because an unfamiliar source stays readable under its own path and
    /// is never attributed to a discipline that does not own it.
    pub fn source(project: &ProjectId, path: &str) -> Result<ObjectRef, Error> {
        let discipline = discipline_of(path).ok_or_else(|| {
            Error::Refused(format!(
                "{path} is not under one of the eleven version 1 directories"
            ))
        })?;
        ObjectRef::new(
            project.clone(),
            Vec::new(),
            discipline,
            ObjectKey::Source {
                path: path.to_owned(),
            },
        )
    }

    /// A reference to one saved result of `experiment` against the read set digest `digest`.
    pub fn result(project: &ProjectId, experiment: &str, digest: &str) -> Result<ObjectRef, Error> {
        ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Result {
                experiment: experiment.to_owned(),
                digest: digest.to_owned(),
            },
        )
    }

    /// The package path this reference names, when it names one directly.
    pub fn path(&self) -> Option<&str> {
        match &self.key {
            ObjectKey::Source { path } => Some(path.as_str()),
            _ => None,
        }
    }

    /// The occurrence path as the Inspector shows it: slot ids joined by `/`, outermost first.
    pub fn occurrence_path(&self) -> String {
        self.occurrence
            .iter()
            .map(|slot| slot.to_string())
            .collect::<Vec<_>>()
            .join("/")
    }

    /// The reading form: `project:discipline@occurrence/key`, as the Inspector words a selection.
    ///
    /// [`fmt::Display`] writes [`ObjectRef::to_text`] instead, because a reference that is printed
    /// is usually one that has to be read back.
    pub fn label(&self) -> String {
        let mut out = format!("{}:{}", self.project, self.discipline);
        if !self.occurrence.is_empty() {
            out.push('@');
            out.push_str(&self.occurrence_path());
        }
        out.push('/');
        out.push_str(&self.key.to_string());
        out
    }

    /// This reference as one line of text:
    /// `ref1|<project>|<occurrence>|<discipline>|<kind>|<key component>...`.
    ///
    /// Explicit rather than derived. `ObjectRef` carries scene ids whose on-disk encoding is a
    /// compatibility contract owned by `lince-journal`; a serde derive here would be a second
    /// encoding of the same identities, and it would admit what [`ObjectRef::new`] refuses. This
    /// form round-trips through [`ObjectRef::from_text`], which validates exactly as `new` does.
    ///
    /// **The separator is unambiguous.** Fields are divided by `|`, and every field is written
    /// with `%` as `%25`, `|` as `%7C`, a line feed as `%0A` and a carriage return as `%0D`.
    /// Nothing else is ever escaped, so a path keeps its spaces and its non-ASCII characters as
    /// they are, a key component containing a separator survives, and a reference is always
    /// exactly one line.
    ///
    /// **The version marker is the first field.** A later format changes `ref1`, so an older
    /// reader refuses it by name instead of reading a value wrongly.
    ///
    /// The occurrence is the slot ids joined by `/`, empty for an object outside a composition.
    /// A scene id is written exactly as its `Display` writes it: the thirty-two lowercase hex
    /// digits of the UUID form, in five dash-separated groups. The key is its
    /// [`ObjectKey::kind`] followed by its [`ObjectKey::components`] in declaration order, one
    /// field each.
    ///
    /// A source whose path holds a separator:
    ///
    /// ```text
    /// ref1|ailuros-divider||experiments|source|experiments/a%7Cb.cir
    /// ```
    pub fn to_text(&self) -> String {
        let mut out = String::from(TEXT_VERSION);
        for field in [
            escape(&self.project.0),
            escape(&self.occurrence_path()),
            escape(self.discipline.id()),
            escape(self.key.kind()),
        ] {
            out.push(FIELD);
            out.push_str(&field);
        }
        for (_, value) in self.key.components() {
            out.push(FIELD);
            out.push_str(&escape(&value));
        }
        out
    }

    /// The reference one line of [`ObjectRef::to_text`] spells.
    ///
    /// The version marker, the discipline and the key kind must be ones this version knows, the
    /// key must carry exactly the components that kind has, and a scene id must be the exact
    /// spelling `Display` writes. The result is then built by [`ObjectRef::new`], so a text form
    /// can carry no empty identity component and no nil id. Every refusal names the field that
    /// failed; nothing is truncated and nothing is guessed at.
    pub fn from_text(text: &str) -> Result<ObjectRef, Error> {
        let fields: Vec<&str> = text.split(FIELD).collect();
        let [
            version,
            project,
            occurrence,
            discipline,
            kind,
            components @ ..,
        ] = fields.as_slice()
        else {
            return Err(Error::Refused(format!(
                "a reference reads \
                 `{TEXT_VERSION}|<project>|<occurrence>|<discipline>|<kind>|<key components>`; \
                 this line carries {} of those five leading fields",
                fields.len()
            )));
        };
        if *version != TEXT_VERSION {
            return Err(Error::Refused(format!(
                "the text form version is {version:?}, which this reader does not know; it reads \
                 {TEXT_VERSION:?}"
            )));
        }
        let project = ProjectId(unescape("project", project)?);
        let occurrence = occurrence_from_text(occurrence)?;
        let named = unescape("discipline", discipline)?;
        let discipline = Discipline::from_id(&named).ok_or_else(|| {
            Error::Refused(format!(
                "the discipline of a reference is {named:?}, which is not one of the eleven"
            ))
        })?;
        let key = key_from_text(&unescape("kind", kind)?, components)?;
        ObjectRef::new(project, occurrence, discipline, key)
    }
}

/// The version marker every text form begins with.
const TEXT_VERSION: &str = "ref1";

/// The field separator of the text form.
const FIELD: char = '|';

/// A field with the separator, the escape character and the line breaks written as `%XX`.
///
/// Nothing else is escaped: a path keeps its spaces and its non-ASCII characters as it has them,
/// and the bytes of a multi-byte character are never any of the four written out here.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '|' => out.push_str("%7C"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(ch),
        }
    }
    out
}

/// The value a field of the text form spells, naming `field` in every refusal.
fn unescape(field: &str, text: &str) -> Result<String, Error> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let digits = bytes.get(at + 1..at + 3).ok_or_else(|| {
            Error::Refused(format!(
                "the {field} of a reference ends in a half-written escape"
            ))
        })?;
        let (Some(high), Some(low)) = (hex(digits[0]), hex(digits[1])) else {
            return Err(Error::Refused(format!(
                "the {field} of a reference carries the escape `%{}`, which is not two hex digits",
                String::from_utf8_lossy(digits)
            )));
        };
        out.push(high << 4 | low);
        at += 3;
    }
    String::from_utf8(out).map_err(|_| {
        Error::Refused(format!(
            "the {field} of a reference is not UTF-8 once its escapes are read"
        ))
    })
}

/// The value of one ASCII hex digit.
fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// The occurrence path a field spells: slot ids joined by `/`, empty for an object that is not
/// inside a composition.
fn occurrence_from_text(text: &str) -> Result<Vec<SlotId>, Error> {
    let text = unescape("occurrence path", text)?;
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split('/')
        .enumerate()
        .map(|(index, part)| {
            Ok(SlotId(parse_pid(
                &format!("occurrence slot {index}"),
                part,
            )?))
        })
        .collect()
}

/// The scene id a field spells: exactly the thirty-two lowercase hex digits that `Pid`'s
/// `Display` writes, in its five dash-separated groups.
///
/// Nothing else is admitted, so one identity has one text and a shortened or re-cased id is a
/// refusal rather than a different id.
pub(crate) fn parse_pid(field: &str, text: &str) -> Result<Pid, Error> {
    const WIDTHS: [usize; 5] = [8, 4, 4, 4, 12];
    let refuse = || {
        Error::Refused(format!(
            "the {field} of a reference is {text:?}, not a scene id of the form \
             00000000-0000-0000-0000-000000000000"
        ))
    };
    let groups: Vec<&str> = text.split('-').collect();
    if groups.len() != WIDTHS.len() {
        return Err(refuse());
    }
    let mut value: u128 = 0;
    for (group, width) in groups.iter().zip(WIDTHS) {
        if group.len() != width
            || !group
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(refuse());
        }
        value = value << (width * 4) | u128::from_str_radix(group, 16).map_err(|_| refuse())?;
    }
    Ok(Pid(value))
}

/// The key a kind and its still-escaped component fields spell.
fn key_from_text(kind: &str, components: &[&str]) -> Result<ObjectKey, Error> {
    match kind {
        "sheet-pin" => {
            let [sheet_path, symbol, pin] =
                key_fields(kind, &["sheet_path", "symbol", "pin"], components)?;
            Ok(ObjectKey::SheetPin {
                sheet_path,
                symbol,
                pin,
            })
        }
        "board-pad" => {
            let [board, footprint, pad] =
                key_fields(kind, &["board", "footprint", "pad"], components)?;
            Ok(ObjectKey::BoardPad {
                board,
                footprint,
                pad,
            })
        }
        "contact" => {
            let [hole] = key_fields(kind, &["hole"], components)?;
            Ok(ObjectKey::Contact { hole })
        }
        "conductor" => {
            let [part] = key_fields(kind, &["part"], components)?;
            Ok(ObjectKey::Conductor { part })
        }
        "copper" => {
            let [board, uuid] = key_fields(kind, &["board", "uuid"], components)?;
            Ok(ObjectKey::Copper { board, uuid })
        }
        "definition" => {
            let [revision] = key_fields(kind, &["definition"], components)?;
            Ok(ObjectKey::Definition(SceneRevisionId(parse_pid(
                "definition",
                &revision,
            )?)))
        }
        "placement" => {
            let [slot] = key_fields(kind, &["placement"], components)?;
            Ok(ObjectKey::Placement(SlotId(parse_pid("placement", &slot)?)))
        }
        "unit" => {
            let [serial] = key_fields(kind, &["serial"], components)?;
            Ok(ObjectKey::Unit { serial })
        }
        "port" => {
            let [occurrence, port] = key_fields(kind, &["occurrence", "port"], components)?;
            Ok(ObjectKey::Port { occurrence, port })
        }
        "source" => {
            let [path] = key_fields(kind, &["path"], components)?;
            Ok(ObjectKey::Source { path })
        }
        "experiment" => {
            let [id] = key_fields(kind, &["id"], components)?;
            Ok(ObjectKey::Experiment { id })
        }
        "result" => {
            let [experiment, digest] = key_fields(kind, &["experiment", "digest"], components)?;
            Ok(ObjectKey::Result { experiment, digest })
        }
        "dependency" => {
            let [id] = key_fields(kind, &["id"], components)?;
            Ok(ObjectKey::Dependency { id })
        }
        "criterion" => {
            let [requirement, criterion] =
                key_fields(kind, &["requirement", "criterion"], components)?;
            Ok(ObjectKey::Criterion {
                requirement,
                criterion,
            })
        }
        other => Err(Error::Refused(format!(
            "the key of a reference is a {other:?}, which is not a kind this version names"
        ))),
    }
}

/// The `N` unescaped components of a key, refusing a line that carries a different number of them.
///
/// A short line and a long one are both refusals: a missing component would silently become an
/// empty identity, and a surplus one would be dropped without a word.
fn key_fields<const N: usize>(
    kind: &str,
    names: &[&str; N],
    components: &[&str],
) -> Result<[String; N], Error> {
    if components.len() != N {
        return Err(Error::Refused(format!(
            "a {kind} reference has the key fields {}; this line carries {} of them",
            names.join(", "),
            components.len()
        )));
    }
    let mut out = [const { String::new() }; N];
    for (index, (name, raw)) in names.iter().zip(components).enumerate() {
        out[index] = unescape(name, raw)?;
    }
    Ok(out)
}

impl fmt::Display for ObjectRef {
    /// The text form, so a printed reference is one [`ObjectRef::from_text`] reads back.
    /// [`ObjectRef::label`] is the reading form for a view.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_text())
    }
}

impl std::str::FromStr for ObjectRef {
    type Err = Error;

    /// Exactly [`ObjectRef::from_text`], so a reference parses in the ordinary Rust way.
    fn from_str(text: &str) -> Result<ObjectRef, Error> {
        ObjectRef::from_text(text)
    }
}

/// What resolving a reference at a revision answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    /// The reference that was resolved.
    pub object: ObjectRef,
    /// The revision the reference was resolved at. `None` for an unsaved draft.
    pub revision: Option<RevisionId>,
    /// The kind of thing it is, as [`ObjectKey::kind`] spells it.
    pub kind: &'static str,
    /// A readable value with its unit, for the Inspector.
    pub value: Option<Quantity>,
    /// What this object links to, and why a link is missing.
    pub links: Vec<Link>,
}

impl Resolved {
    /// The links that should exist and do not.
    pub fn missing(&self) -> Vec<&Link> {
        self.links
            .iter()
            .filter(|link| matches!(link, Link::Missing { .. }))
            .collect()
    }
}

/// Every actionable handle, meter, signal and finding exposes one of these: a named control and a
/// readable value with units.
///
/// `text` is the value as a builder reads it, kept beside the number so a measurement stays
/// selectable text even when the drawing is unloaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Quantity {
    /// The number, in the unit named below.
    pub value: f64,
    /// The unit symbol, such as `V`, `A`, `mm` or `K`.
    pub unit: String,
    /// The value as displayed, including its unit.
    pub text: String,
}

impl Quantity {
    /// A quantity whose display text is the number and the unit with one space between them.
    pub fn new(value: f64, unit: &str) -> Quantity {
        Quantity {
            value,
            unit: unit.to_owned(),
            text: format!("{value} {unit}"),
        }
    }

    /// A quantity with an explicit display text, for a value rounded or formatted for reading.
    pub fn displayed(value: f64, unit: &str, text: &str) -> Quantity {
        Quantity {
            value,
            unit: unit.to_owned(),
            text: text.to_owned(),
        }
    }
}

/// A relation from one object to another, or the relation that is absent.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// The relation holds, and this is what it reaches.
    To {
        /// The relation name, such as `net`, `pad`, `model` or `last-check`.
        relation: &'static str,
        /// What the relation reaches.
        object: ObjectRef,
    },
    /// The relation that should exist and does not, with the editor that would create it. Explain
    /// each missing link; never invent an identity.
    Missing {
        /// The relation name that is absent.
        relation: &'static str,
        /// Why it is absent, in a builder's words.
        reason: String,
        /// The editor that would create it, such as `bindings` or `bench`.
        editor: &'static str,
    },
}

impl Link {
    /// The relation name, present or missing.
    pub fn relation(&self) -> &'static str {
        match self {
            Link::To { relation, .. } | Link::Missing { relation, .. } => relation,
        }
    }
}
