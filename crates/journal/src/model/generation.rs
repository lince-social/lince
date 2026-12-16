//! Generated scene candidates (stage 092; DWC.4; tasks GEN.T01 to GEN.T04): a Fiote worker turns
//! a prompt into a bounded recipe of typed authoring operations, which is validated, laid out and
//! settled into an editable candidate, previewed natively and adopted through stage 041's command
//! path.
//!
//! **The worker** ([`Worker`]) advertises what it does ([`Capabilities`]: model and version, the
//! modalities it takes, the operations and relations it may emit, its object limit and whether
//! it honours a seed) and answers a [`Job`] (the prompt, the units, the target box, the permitted
//! assets by name, the landmarks to keep, the seed, and the failures of earlier attempts) with
//! a recipe: one line a step,
//!
//! ```text
//! place <asset> as <key> size <width> <height> <depth> <relation>
//! ```
//!
//! where the relation is `at <x> <z>`, `against north|south|east|west`, `near <key or landmark>
//! [clearance <metres>]` or `on <key>`. The worker emits relations, not coordinates it cannot
//! check (DWC.4).
//!
//! **Validation before execution.** Every step's operation, asset, key, sizes and relation is
//! checked against what this module implements, what the worker advertised and the assets the
//! room permits; an invalid or unsupported step refuses the whole recipe with its line and why,
//! and the worker is asked again with those details, at most [`MAX_REPAIRS`] times
//! ([`Failed::Exhausted`] keeps every detail).
//!
//! **Layout and settling.** A small solver places each step in order: from its relation's
//! position it searches outward on a half-metre grid for a footprint inside the box that keeps
//! [`CLEARANCE`] from every landmark and every piece already placed; a piece `on` another stands
//! on its top and must fit its footprint. A settle check then confirms every piece stands on the
//! floor or on its support, inside the box. Landmarks are never moved, and their poses are
//! compared again when the candidate is adopted.
//!
//! **The candidate** ([`Candidate`]) carries the method (worker, model, version, seed and
//! whether the result is reproducible), the prompt and its revision, the validated recipe and its
//! revision, the captured target revision and frame, the retained landmarks, every generated
//! object with its estimated provenance, the attempts and the failures. [`Candidate::preview`]
//! holds it as a native preview overlay; [`Candidate::adopt`] submits each object as an
//! [`Operation::Place`] through the furnishing delegation's desk, after checking the target
//! revision and the budget, so the receipts, the scope, the room's box and undo are 041's.
//!
//! Nothing here contacts a model provider: tests and the laboratory use [`ScriptedWorker`].

use std::collections::BTreeMap;
use std::fmt;

use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocError, DocOp, Document, Placement, Pose,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

use super::chunks::Chunks;
use super::codec::Edit;
use super::delegation::{Desk, Done, Operation, Refused, Room};
use super::overlay::{Kind, Overlay};
use super::store::ModelStore;
use super::tree::{Revision, digest};
use crate::storage::Storage;

/// The most objects one recipe places.
pub const MAX_OBJECTS: usize = 32;
/// The repairs a job asks for after a refused recipe.
pub const MAX_REPAIRS: u32 = 2;
/// The largest recipe read, in bytes.
pub const MAX_RECIPE: usize = 8 * 1024;
/// The longest prompt, in bytes.
pub const MAX_PROMPT: usize = 1024;
/// The most landmarks a request keeps.
pub const MAX_LANDMARKS: usize = 8;
/// The least gap between two footprints, in metres.
pub const CLEARANCE: f64 = 0.5;
/// The units of every size and position.
pub const UNITS: &str = "m";
/// The operations this module carries out, and the relations its solver lays out.
pub const OPERATIONS: [&str; 1] = ["place"];
pub const RELATIONS: [&str; 4] = ["at", "against", "near", "on"];
/// The modality a prompt-only job needs.
pub const PROMPT: &str = "prompt";
/// The solver's grid step and how far it searches, in steps each way.
const STEP: f64 = 0.5;
const REACH: i32 = 16;
/// The longest key of a step.
const MAX_KEY: usize = 32;

/// What a worker advertises.
#[derive(Clone, Debug, PartialEq)]
pub struct Capabilities {
    pub model: Text,
    pub version: Text,
    /// What it takes: `prompt`, and any reference kinds.
    pub modalities: Vec<Text>,
    pub operations: Vec<Text>,
    pub relations: Vec<Text>,
    pub max_objects: usize,
    /// It gives the same recipe for the same job and seed.
    pub seeded: bool,
}

impl Capabilities {
    /// The scripted worker's: prompt only, every operation and relation implemented here.
    pub fn scripted() -> Capabilities {
        Capabilities {
            model: Text::from("scripted scene worker"),
            version: Text::from("1"),
            modalities: vec![Text::from(PROMPT)],
            operations: OPERATIONS.iter().map(|o| Text::from(*o)).collect(),
            relations: RELATIONS.iter().map(|r| Text::from(*r)).collect(),
            max_objects: MAX_OBJECTS,
            seeded: true,
        }
    }
}

/// What a worker is asked.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub prompt: Text,
    pub units: &'static str,
    /// The target box's sides, in its frame.
    pub size: [f64; 3],
    /// The assets it may place, by name.
    pub assets: Vec<Text>,
    /// The landmarks it must keep, by name, with where each stands in the frame.
    pub landmarks: Vec<(Text, [f64; 3])>,
    pub seed: Option<u64>,
    /// 1 for the first attempt.
    pub attempt: u32,
    /// Why earlier attempts were refused, line by line.
    pub failures: Vec<Text>,
}

/// A scene worker: given a job, a recipe, or why it gives none.
pub trait Worker {
    fn capabilities(&self) -> Capabilities;
    fn generate(&mut self, job: &Job) -> Result<Text, Text>;
}

/// A worker that answers by a script: tests and the laboratory use it, never a real provider.
pub struct ScriptedWorker<F> {
    pub capabilities: Capabilities,
    pub script: F,
}

impl<F: FnMut(&Job) -> Result<Text, Text>> Worker for ScriptedWorker<F> {
    fn capabilities(&self) -> Capabilities {
        self.capabilities.clone()
    }
    fn generate(&mut self, job: &Job) -> Result<Text, Text> {
        (self.script)(job)
    }
}

/// A placement the generated scene must keep where it is, with its footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landmark {
    pub slot: SlotId,
    /// Its sides, in metres.
    pub size: [f64; 3],
}

/// What is asked: a prompt, the room it fills (its frame, box and permitted assets), the
/// landmarks it keeps and a seed.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub prompt: &'a str,
    pub room: &'a Room,
    pub landmarks: &'a [Landmark],
    pub seed: Option<u64>,
}

/// The side of the box a piece stands against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    North,
    South,
    East,
    West,
}

/// Where a step stands, as the worker relates it.
#[derive(Clone, Debug, PartialEq)]
pub enum Relation {
    At { x: f64, z: f64 },
    Against(Side),
    Near { of: Text, clearance: f64 },
    On(Text),
}

/// One validated step of a recipe.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// Its line in the recipe, from 1.
    pub line: usize,
    pub key: Text,
    pub asset: RevisionId,
    pub name: Text,
    pub size: [f64; 3],
    pub relation: Relation,
}

/// Why a step was refused.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub line: usize,
    pub why: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.why)
    }
}

/// How a generated object came to be: generated, its position and dimensions estimated, not
/// measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Provenance {
    /// The worker, model and version that generated it.
    pub method: Text,
    /// The recipe step it comes from.
    pub step: usize,
    pub estimated: bool,
}

/// One object of the candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Generated {
    pub key: Text,
    pub asset: RevisionId,
    pub name: Text,
    /// Where it stands in the frame: the middle of its footprint, at its base.
    pub at: [Coordinate; 3],
    pub size: [f64; 3],
    /// The object it stands on, if not the floor.
    pub on: Option<Text>,
    pub provenance: Provenance,
}

/// What the settle check found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settled {
    pub floor: usize,
    pub stacked: usize,
}

/// A landmark as the candidate captured it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Retained {
    pub slot: SlotId,
    pub pose: Pose,
    pub size: [f64; 3],
}

/// The method that made a candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Method {
    pub worker: Text,
    pub model: Text,
    pub version: Text,
    pub seed: Option<u64>,
    /// The same job and seed give the same recipe.
    pub reproducible: bool,
}

/// An editable scene candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub method: Method,
    pub prompt: Text,
    pub prompt_revision: Revision,
    /// The validated recipe, as the worker gave it, and its revision.
    pub recipe: Text,
    pub recipe_revision: Revision,
    /// The store revision and log position it was made from, and the frame it fills.
    pub target: Revision,
    pub seen: u64,
    pub frame: SlotId,
    pub retained: Vec<Retained>,
    pub objects: Vec<Generated>,
    pub settled: Settled,
    pub attempts: u32,
    /// Why earlier attempts were refused.
    pub failures: Vec<Text>,
}

/// Why no candidate was made.
#[derive(Clone, Debug, PartialEq)]
pub enum Failed {
    /// No worker is connected.
    NoWorker,
    /// The request is malformed or contradicts itself.
    Invalid(String),
    /// The worker cannot do what is asked.
    Unsupported(String),
    /// The worker gave no recipe.
    Worker(Text),
    /// Every attempt was refused.
    Exhausted { attempts: u32, failures: Vec<Text> },
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::NoWorker => f.write_str("no scene worker is connected"),
            Failed::Invalid(why) => write!(f, "the request is invalid: {why}"),
            Failed::Unsupported(why) => write!(f, "the worker cannot do it: {why}"),
            Failed::Worker(why) => write!(f, "the worker gave no recipe: {why}"),
            Failed::Exhausted { attempts, failures } => write!(
                f,
                "{attempts} attempts were refused; the last: {}",
                failures.last().map_or("", |t| &**t)
            ),
        }
    }
}

impl std::error::Error for Failed {}

/// A candidate held as a native preview: the overlay, and the slot each object has in it.
#[derive(Clone, Debug)]
pub struct Preview {
    pub overlay: Overlay,
    pub slots: Vec<(Text, SlotId)>,
}

/// A candidate adopted: the slot each object has in the document, and the receipts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adopted {
    pub slots: Vec<(Text, SlotId)>,
    pub receipts: Vec<Done>,
}

/// Why a candidate was not adopted, or not wholly.
#[derive(Debug)]
pub enum NotAdopted {
    /// The document changed since the candidate was made.
    Stale,
    /// The delegation has fewer edits left than the candidate has objects.
    Budget,
    /// A landmark moved.
    Landmark,
    /// The desk refused an object: the objects before it were adopted.
    Refused { key: Text, why: Refused },
}

impl fmt::Display for NotAdopted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotAdopted::Stale => f.write_str("the document changed since the candidate was made"),
            NotAdopted::Budget => f.write_str("the delegation has too few edits left"),
            NotAdopted::Landmark => f.write_str("a landmark moved"),
            NotAdopted::Refused { key, why } => write!(f, "{key} was refused: {why}"),
        }
    }
}

impl std::error::Error for NotAdopted {}

/// `v` metres to the nearest millimetre, typed.
fn mm(v: f64) -> Coordinate {
    let mantissa = (v * 1_000.0).round() as i128;
    Coordinate::typed(Decimal { mantissa, scale: 3 })
}

/// A plain decimal: an optional minus, digits, and at most six after a point.
fn decimal(text: &str) -> Option<f64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() || fraction.len() > 6 || (digits.contains('.') && fraction.is_empty()) {
        return None;
    }
    let mut mantissa: i128 = 0;
    for c in whole.chars().chain(fraction.chars()) {
        let d = c.to_digit(10)?;
        mantissa = mantissa.checked_mul(10)?.checked_add(i128::from(d))?;
    }
    if negative {
        mantissa = mantissa.checked_neg()?;
    }
    let scale = u8::try_from(fraction.len()).ok()?;
    Some(Decimal { mantissa, scale }.to_f64())
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The permitted assets of `room` that `doc` holds, by key and name.
fn permitted(doc: &Document, room: &Room) -> Vec<(RevisionId, Text)> {
    room.assets
        .iter()
        .filter_map(|key| doc.definitions.get(key).map(|d| (*key, d.name.clone())))
        .collect()
}

/// A landmark's name in `doc`.
fn landmark_name(doc: &Document, slot: SlotId) -> Option<Text> {
    let placement = doc.placements.get(&slot)?;
    doc.definitions
        .get(&placement.definition)
        .map(|d| d.name.clone())
}

/// Parses and validates `recipe`: every problem, or the steps.
pub fn parse(
    recipe: &str,
    capabilities: &Capabilities,
    assets: &[(RevisionId, Text)],
    landmarks: &[Text],
    size: [f64; 3],
) -> Result<Vec<Step>, Vec<Problem>> {
    let mut steps: Vec<Step> = Vec::new();
    let mut problems = Vec::new();
    if recipe.len() > MAX_RECIPE {
        problems.push(Problem {
            line: 0,
            why: format!("the recipe is longer than {MAX_RECIPE} bytes"),
        });
        return Err(problems);
    }
    let limit = capabilities.max_objects.min(MAX_OBJECTS);
    for (i, text) in recipe.lines().enumerate() {
        let line = i.saturating_add(1);
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() || words[0].starts_with('#') {
            continue;
        }
        match step(line, &words, capabilities, assets, landmarks, &steps, size) {
            Ok(s) => steps.push(s),
            Err(why) => problems.push(Problem { line, why }),
        }
    }
    if steps.len().saturating_add(problems.len()) > limit {
        problems.push(Problem {
            line: 0,
            why: format!("a recipe places at most {limit} objects"),
        });
    }
    if steps.is_empty() && problems.is_empty() {
        problems.push(Problem {
            line: 0,
            why: "the recipe places nothing".into(),
        });
    }
    if problems.is_empty() {
        Ok(steps)
    } else {
        Err(problems)
    }
}

/// One line of a recipe.
fn step(
    line: usize,
    words: &[&str],
    capabilities: &Capabilities,
    assets: &[(RevisionId, Text)],
    landmarks: &[Text],
    earlier: &[Step],
    size: [f64; 3],
) -> Result<Step, String> {
    let advertised = |list: &[Text], word: &str| list.iter().any(|w| &**w == word);
    let operation = words[0];
    if !OPERATIONS.contains(&operation) {
        return Err(format!("unsupported operation `{operation}`"));
    }
    if !advertised(&capabilities.operations, operation) {
        return Err(format!("`{operation}` is not advertised by the worker"));
    }
    let [
        _,
        asset,
        as_word,
        key,
        size_word,
        w,
        h,
        d,
        relation,
        rest @ ..,
    ] = words
    else {
        return Err("expected `place <asset> as <key> size <w> <h> <d> <relation>`".into());
    };
    if *as_word != "as" || *size_word != "size" {
        return Err("expected `place <asset> as <key> size <w> <h> <d> <relation>`".into());
    }
    let Some((key_of, name)) = assets
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(asset))
        .cloned()
    else {
        return Err(format!("`{asset}` is not a permitted asset"));
    };
    if !valid_key(key) {
        return Err(format!(
            "`{key}` is not a key of 1 to {MAX_KEY} lowercase letters, digits or dashes"
        ));
    }
    if earlier.iter().any(|s| &*s.key == *key) {
        return Err(format!("`{key}` is used twice"));
    }
    let mut sides = [0.0; 3];
    for (i, word) in [w, h, d].into_iter().enumerate() {
        match decimal(word) {
            Some(v) if v > 0.0 && v <= size[i] => sides[i] = v,
            _ => {
                return Err(format!(
                    "size `{word}` is not a positive length within the box"
                ));
            }
        }
    }
    if !advertised(&capabilities.relations, relation) {
        return Err(if RELATIONS.contains(relation) {
            format!("relation `{relation}` is not advertised by the worker")
        } else {
            format!("unsupported relation `{relation}`")
        });
    }
    let known = |of: &str| {
        earlier.iter().any(|s| &*s.key == of)
            || landmarks.iter().any(|l| l.eq_ignore_ascii_case(of))
    };
    let relation = match (*relation, rest) {
        ("at", [x, z]) => match (decimal(x), decimal(z)) {
            (Some(x), Some(z)) => Relation::At { x, z },
            _ => return Err("`at` takes two decimals".into()),
        },
        ("against", [side]) => Relation::Against(match *side {
            "north" => Side::North,
            "south" => Side::South,
            "east" => Side::East,
            "west" => Side::West,
            other => return Err(format!("`{other}` is not a side")),
        }),
        ("near", [of]) if known(of) => Relation::Near {
            of: Text::from(*of),
            clearance: CLEARANCE,
        },
        ("near", [of, "clearance", c]) if known(of) => match decimal(c) {
            Some(c) if (0.0..=size[0].max(size[2])).contains(&c) => Relation::Near {
                of: Text::from(*of),
                clearance: c.max(CLEARANCE),
            },
            _ => return Err(format!("clearance `{c}` is not a length within the box")),
        },
        ("near", [of, ..]) => {
            return Err(format!("`{of}` is neither an earlier key nor a landmark"));
        }
        ("on", [of]) if earlier.iter().any(|s| &*s.key == *of) => Relation::On(Text::from(*of)),
        ("on", _) => return Err("`on` names one earlier key".into()),
        (other, _) => return Err(format!("`{other}` is given the wrong words")),
    };
    Ok(Step {
        line,
        key: Text::from(*key),
        asset: key_of,
        name,
        size: sides,
        relation,
    })
}

/// A footprint on the floor: its lowest and highest X and Z.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Footprint {
    x: [f64; 2],
    z: [f64; 2],
}

impl Footprint {
    fn around(x: f64, z: f64, size: [f64; 3]) -> Footprint {
        Footprint {
            x: [x - size[0] / 2.0, x + size[0] / 2.0],
            z: [z - size[2] / 2.0, z + size[2] / 2.0],
        }
    }

    fn middle(&self) -> (f64, f64) {
        ((self.x[0] + self.x[1]) / 2.0, (self.z[0] + self.z[1]) / 2.0)
    }

    /// At least `gap` apart.
    fn apart(&self, other: &Footprint, gap: f64) -> bool {
        self.x[1] + gap <= other.x[0]
            || other.x[1] + gap <= self.x[0]
            || self.z[1] + gap <= other.z[0]
            || other.z[1] + gap <= self.z[0]
    }

    fn within(&self, outer: &Footprint) -> bool {
        self.x[0] >= outer.x[0]
            && self.x[1] <= outer.x[1]
            && self.z[0] >= outer.z[0]
            && self.z[1] <= outer.z[1]
    }
}

/// A piece the solver placed.
#[derive(Clone, Debug)]
struct Laid {
    key: Text,
    footprint: Footprint,
    base: f64,
    height: f64,
    on: Option<Text>,
}

/// The offsets the solver tries, nearest first.
fn offsets() -> Vec<(f64, f64)> {
    let mut out: Vec<(i32, i32)> = Vec::new();
    for i in -REACH..=REACH {
        for j in -REACH..=REACH {
            out.push((i, j));
        }
    }
    out.sort_by_key(|(i, j)| (i * i + j * j, *i, *j));
    out.into_iter()
        .map(|(i, j)| (f64::from(i) * STEP, f64::from(j) * STEP))
        .collect()
}

/// Lays out `steps` in `room`, keeping clear of `fixed` (each landmark's name and footprint),
/// and settles them.
fn solve(
    steps: &[Step],
    room: &Room,
    fixed: &[(Text, Footprint)],
) -> Result<(Vec<Laid>, Settled), Vec<Problem>> {
    let floor = Footprint {
        x: [room.min[0], room.max[0]],
        z: [room.min[2], room.max[2]],
    };
    let mut laid: Vec<Laid> = Vec::new();
    let tries = offsets();
    for s in steps {
        let fail = |why: String| vec![Problem { line: s.line, why }];
        let (start, gap) = match &s.relation {
            Relation::At { x, z } => ((*x, *z), CLEARANCE),
            Relation::Against(side) => {
                let (mx, mz) = floor.middle();
                let start = match side {
                    Side::North => (mx, floor.z[1] - s.size[2] / 2.0),
                    Side::South => (mx, floor.z[0] + s.size[2] / 2.0),
                    Side::East => (floor.x[1] - s.size[0] / 2.0, mz),
                    Side::West => (floor.x[0] + s.size[0] / 2.0, mz),
                };
                (start, CLEARANCE)
            }
            Relation::Near { of, clearance } => {
                let referent = laid
                    .iter()
                    .find(|l| l.key == *of)
                    .map(|l| l.footprint)
                    .or_else(|| {
                        fixed
                            .iter()
                            .find(|(n, _)| n.eq_ignore_ascii_case(of))
                            .map(|(_, f)| *f)
                    });
                let Some(r) = referent else {
                    return Err(fail(format!("`{of}` is not placed")));
                };
                let (_, rz) = r.middle();
                ((r.x[1] + clearance + s.size[0] / 2.0, rz), *clearance)
            }
            Relation::On(support) => {
                let Some(under) = laid.iter().find(|l| l.key == *support) else {
                    return Err(fail(format!("`{support}` is not placed")));
                };
                let (x, z) = under.footprint.middle();
                let footprint = Footprint::around(x, z, s.size);
                let base = under.base + under.height;
                if !footprint.within(&under.footprint) {
                    return Err(fail(format!("it does not fit on `{support}`")));
                }
                if laid.iter().any(|l| l.on.as_ref() == Some(support)) {
                    return Err(fail(format!("`{support}` already holds a piece")));
                }
                if base + s.size[1] > room.max[1] {
                    return Err(fail("it rises above the box".into()));
                }
                laid.push(Laid {
                    key: s.key.clone(),
                    footprint,
                    base,
                    height: s.size[1],
                    on: Some(support.clone()),
                });
                continue;
            }
        };
        if room.min[1] + s.size[1] > room.max[1] {
            return Err(fail("it rises above the box".into()));
        }
        let fits = |f: &Footprint| {
            f.within(&floor)
                && fixed.iter().all(|(_, l)| f.apart(l, gap))
                && laid
                    .iter()
                    .filter(|l| l.on.is_none())
                    .all(|l| f.apart(&l.footprint, gap))
        };
        let Some(footprint) = tries
            .iter()
            .map(|(dx, dz)| Footprint::around(start.0 + dx, start.1 + dz, s.size))
            .find(fits)
        else {
            return Err(fail("no room is left for it".into()));
        };
        laid.push(Laid {
            key: s.key.clone(),
            footprint,
            base: room.min[1],
            height: s.size[1],
            on: None,
        });
    }
    settle(&laid, room).map(|settled| (laid, settled))
}

/// The settle check: every piece stands on the floor or on the top of its support, inside the
/// box.
fn settle(laid: &[Laid], room: &Room) -> Result<Settled, Vec<Problem>> {
    let floor = Footprint {
        x: [room.min[0], room.max[0]],
        z: [room.min[2], room.max[2]],
    };
    let mut settled = Settled::default();
    for l in laid {
        let standing = match &l.on {
            None => (l.base - room.min[1]).abs() < 1e-9 && l.footprint.within(&floor),
            Some(support) => laid.iter().any(|u| {
                u.key == *support
                    && (l.base - (u.base + u.height)).abs() < 1e-9
                    && l.footprint.within(&u.footprint)
            }),
        };
        if !standing || l.base + l.height > room.max[1] {
            return Err(vec![Problem {
                line: 0,
                why: format!("`{}` does not settle", l.key),
            }]);
        }
        if l.on.is_some() {
            settled.stacked = settled.stacked.saturating_add(1);
        } else {
            settled.floor = settled.floor.saturating_add(1);
        }
    }
    Ok(settled)
}

/// Checks a request is compatible with the document and the worker before anything is asked.
fn check(doc: &Document, capabilities: &Capabilities, request: &Request<'_>) -> Result<(), Failed> {
    let prompt = request.prompt;
    if prompt.trim().is_empty() || prompt.len() > MAX_PROMPT || prompt.chars().any(char::is_control)
    {
        return Err(Failed::Invalid(format!(
            "a prompt is 1 to {MAX_PROMPT} bytes of plain text"
        )));
    }
    if !capabilities.modalities.iter().any(|m| &**m == PROMPT) {
        return Err(Failed::Unsupported("it takes no prompt".into()));
    }
    if !OPERATIONS
        .iter()
        .any(|o| capabilities.operations.iter().any(|a| &**a == *o))
    {
        return Err(Failed::Unsupported(
            "it advertises no operation implemented here".into(),
        ));
    }
    let room = request.room;
    if !room.valid() || !doc.placements.contains_key(&room.frame) {
        return Err(Failed::Invalid(
            "the room is not a box of the document".into(),
        ));
    }
    if permitted(doc, room).is_empty() {
        return Err(Failed::Invalid("the room permits no asset".into()));
    }
    if request.landmarks.len() > MAX_LANDMARKS {
        return Err(Failed::Invalid(format!(
            "a request keeps at most {MAX_LANDMARKS} landmarks"
        )));
    }
    let floor = Footprint {
        x: [room.min[0], room.max[0]],
        z: [room.min[2], room.max[2]],
    };
    for landmark in request.landmarks {
        let Some(placement) = doc.placements.get(&landmark.slot) else {
            return Err(Failed::Invalid("a landmark is not in the document".into()));
        };
        if placement.parent != Some(room.frame) {
            return Err(Failed::Invalid("a landmark stands outside the room".into()));
        }
        let at = placement.pose.metres();
        if !Footprint::around(at[0], at[2], landmark.size).within(&floor)
            || landmark.size.iter().any(|s| !s.is_finite() || *s <= 0.0)
        {
            return Err(Failed::Invalid(
                "a landmark's footprint does not fit in the room".into(),
            ));
        }
    }
    Ok(())
}

/// Lay out a supplied recipe in a private projection. The projection owns the
/// coordinates and the asset permit. This produces estimated geometry only,
/// never a document candidate, a publication grant or a provider request.
pub fn layout_recipe(
    recipe: &str,
    room: &Room,
    assets: &[(RevisionId, Text)],
    landmarks: &[(Text, [f64; 3], [f64; 3])],
) -> Result<Vec<Generated>, Vec<Problem>> {
    if !room.valid()
        || assets.is_empty()
        || assets.len() > super::delegation::room::MAX_ASSETS
        || assets.iter().any(|(id, _)| !room.assets.contains(id))
        || landmarks.len() > MAX_LANDMARKS
        || landmarks.iter().any(|(_, at, size)| {
            !at.iter().all(|x| x.is_finite())
                || !size.iter().all(|x| x.is_finite() && *x > 0.)
        })
    {
        return Err(vec![Problem {
            line: 0,
            why: "invalid placement region, asset permit or landmarks".into(),
        }]);
    }
    let fixed: Vec<_> = landmarks.iter()
        .map(|(name, at, size)| (name.clone(), Footprint::around(at[0], at[2], *size)))
        .collect();
    let capabilities = Capabilities {
        model: Text::from("supplied placement recipe"),
        ..Capabilities::scripted()
    };
    arrange(recipe, &capabilities, room, assets, &fixed).map(|(objects, _)| objects)
}

fn arrange(
    recipe: &str,
    capabilities: &Capabilities,
    room: &Room,
    assets: &[(RevisionId, Text)],
    fixed: &[(Text, Footprint)],
) -> Result<(Vec<Generated>, Settled), Vec<Problem>> {
    let names: Vec<_> = fixed.iter().map(|(name, _)| name.clone()).collect();
    let steps = parse(recipe, capabilities, assets, &names, room.size())?;
    let (laid, settled) = solve(&steps, room, fixed)?;
    let method_name = format!("{} {}", capabilities.model, capabilities.version);
    let objects = steps
        .iter()
        .zip(&laid)
        .map(|(s, l)| {
            let (x, z) = l.footprint.middle();
            Generated {
                key: s.key.clone(),
                asset: s.asset,
                name: s.name.clone(),
                at: [mm(x), mm(l.base), mm(z)],
                size: s.size,
                on: l.on.clone(),
                provenance: Provenance {
                    method: Text::from(method_name.as_str()),
                    step: s.line,
                    estimated: true,
                },
            }
        })
        .collect();
    Ok((objects, settled))
}

/// Asks `worker` for a scene filling `request.room`, keeping its landmarks, and makes the
/// candidate: validated, laid out, settled and checked against the landmarks. A refused recipe
/// is asked again with its problems, at most [`MAX_REPAIRS`] times.
pub fn generate<S: Storage, C: Chunks>(
    store: &ModelStore<S, C>,
    worker: Option<&mut dyn Worker>,
    request: &Request<'_>,
) -> Result<Candidate, Failed> {
    let worker = worker.ok_or(Failed::NoWorker)?;
    let capabilities = worker.capabilities();
    let doc = store.document();
    check(doc, &capabilities, request)?;
    let room = request.room;
    let assets = permitted(doc, room);
    let mut names = Vec::new();
    let mut fixed = Vec::new();
    let mut retained = Vec::new();
    for landmark in request.landmarks {
        let placement = &doc.placements[&landmark.slot];
        let at = placement.pose.metres();
        let name = landmark_name(doc, landmark.slot).unwrap_or_else(|| Text::from("landmark"));
        names.push((name.clone(), at));
        fixed.push((name, Footprint::around(at[0], at[2], landmark.size)));
        retained.push(Retained {
            slot: landmark.slot,
            pose: placement.pose,
            size: landmark.size,
        });
    }
    let mut failures: Vec<Text> = Vec::new();
    let attempts = MAX_REPAIRS.saturating_add(1);
    for attempt in 1..=attempts {
        let job = Job {
            prompt: Text::from(request.prompt),
            units: UNITS,
            size: room.size(),
            assets: assets.iter().map(|(_, n)| n.clone()).collect(),
            landmarks: names.clone(),
            seed: request.seed,
            attempt,
            failures: failures.clone(),
        };
        let recipe = worker.generate(&job).map_err(Failed::Worker)?;
        let (objects, settled) = match arrange(&recipe, &capabilities, room, &assets, &fixed) {
            Ok(done) => done,
            Err(problems) => {
                failures.extend(
                    problems
                        .iter()
                        .map(|p| Text::from(format!("attempt {attempt}: {p}"))),
                );
                continue;
            }
        };
        return Ok(Candidate {
            method: Method {
                worker: Text::from("Fiote scene worker"),
                model: capabilities.model.clone(),
                version: capabilities.version.clone(),
                seed: request.seed,
                reproducible: capabilities.seeded && request.seed.is_some(),
            },
            prompt: Text::from(request.prompt),
            prompt_revision: Revision(digest(request.prompt.as_bytes())),
            recipe_revision: Revision(digest(recipe.as_bytes())),
            recipe,
            target: store.revision(),
            seen: store.seen(),
            frame: room.frame,
            retained,
            objects,
            settled,
            attempts: attempt,
            failures,
        });
    }
    Err(Failed::Exhausted { attempts, failures })
}

impl Candidate {
    /// Holds the candidate as a native preview over the store's document: one unpublished edit
    /// placing every object in the frame. Nothing else sees it.
    pub fn preview<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
    ) -> Result<Preview, DocError> {
        let mut overlay = Overlay::hold(store, Kind::Preview, None);
        let mut slots = Vec::new();
        let mut ops = Vec::new();
        for object in &self.objects {
            let slot = SlotId::generate();
            let mut placement = Placement::new(object.asset, Pose::at(object.at));
            placement.parent = Some(self.frame);
            ops.push(DocOp::Place { slot, placement });
            slots.push((object.key.clone(), slot));
        }
        overlay.push(Edit {
            request: Text::from(format!("preview-{}", self.recipe_revision.short())),
            actor: None,
            ops,
        })?;
        Ok(Preview { overlay, slots })
    }

    /// Whether every retained landmark stands in `doc` as the candidate captured it.
    pub fn landmarks_kept(&self, doc: &Document) -> bool {
        self.retained
            .iter()
            .all(|r| doc.placements.get(&r.slot).map(|p| p.pose) == Some(r.pose))
    }

    /// Adopts the candidate through the furnishing delegation `delegation` of `desk`: each
    /// object one placement, asked and answered on the desk's command path, while the document
    /// is still the revision the candidate was made from and the delegation has an edit for
    /// every object.
    pub fn adopt<S: Storage, C: Chunks>(
        &self,
        desk: &mut Desk,
        store: &mut ModelStore<S, C>,
        delegation: &str,
    ) -> Result<Adopted, NotAdopted> {
        if store.revision() != self.target {
            return Err(NotAdopted::Stale);
        }
        let left = desk.delegation(delegation).map_or(0, |d| d.left());
        if usize::try_from(left).unwrap_or(0) < self.objects.len() {
            return Err(NotAdopted::Budget);
        }
        let mut adopted = Adopted::default();
        for object in &self.objects {
            let refused = |why| NotAdopted::Refused {
                key: object.key.clone(),
                why,
            };
            let brief = format!("generated {}", object.key);
            let ask = desk
                .queue(&*store, delegation, &brief, None)
                .map_err(refused)?;
            let operation = Operation::Place {
                asset: object.asset,
                parent: Some(self.frame),
                at: object.at,
            };
            let done = desk
                .answer(store, &ask.request, &operation)
                .map_err(refused)?;
            if let Some(slot) = done.created.first() {
                adopted.slots.push((object.key.clone(), *slot));
            }
            adopted.receipts.push(done);
        }
        if !self.landmarks_kept(store.document()) {
            return Err(NotAdopted::Landmark);
        }
        Ok(adopted)
    }
}

/// The edge of the fixture's square, and its height, in metres.
pub const SQUARE_SIDE: f64 = 24.0;
pub const SQUARE_HEIGHT: f64 = 8.0;
/// The fountain's sides, in metres.
pub const FOUNTAIN: [f64; 3] = [4.0, 2.5, 4.0];

/// The identities of the village square fixture: a small fictional scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VillageSquare {
    /// The catalogue document that supplies the street furniture.
    pub catalogue: DocumentId,
    pub square_part: RevisionId,
    pub fountain_part: RevisionId,
    pub bench: RevisionId,
    pub tree: RevisionId,
    pub kiosk: RevisionId,
    pub lantern: RevisionId,
    /// Supplied, not permitted.
    pub tower: RevisionId,
    /// The square, at the root's origin: the frame the scene fills.
    pub square: SlotId,
    /// The named landmark, in the middle of the square.
    pub fountain: SlotId,
}

fn part(name: &str, source: Option<DocumentId>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

/// A new document holding the village square: the square, its fountain, and a catalogue of a
/// bench, a tree, a kiosk, a lantern and a tower.
pub fn village_square() -> (Document, VillageSquare) {
    let ids = VillageSquare {
        catalogue: DocumentId::generate(),
        square_part: RevisionId::generate(),
        fountain_part: RevisionId::generate(),
        bench: RevisionId::generate(),
        tree: RevisionId::generate(),
        kiosk: RevisionId::generate(),
        lantern: RevisionId::generate(),
        tower: RevisionId::generate(),
        square: SlotId::generate(),
        fountain: SlotId::generate(),
    };
    let mut doc = Document::new();
    doc.definitions
        .insert(ids.square_part, part("Square", None));
    doc.definitions
        .insert(ids.fountain_part, part("Fountain", None));
    let supplied = Some(ids.catalogue);
    for (key, name) in [
        (ids.bench, "Bench"),
        (ids.tree, "Tree"),
        (ids.kiosk, "Kiosk"),
        (ids.lantern, "Lantern"),
        (ids.tower, "Tower"),
    ] {
        doc.definitions.insert(key, part(name, supplied));
    }
    doc.placements.insert(
        ids.square,
        Placement::new(ids.square_part, Pose::at([mm(0.0); 3])),
    );
    let middle = SQUARE_SIDE / 2.0;
    let mut fountain = Placement::new(
        ids.fountain_part,
        Pose::at([mm(middle), mm(0.0), mm(middle)]),
    );
    fountain.parent = Some(ids.square);
    doc.placements.insert(ids.fountain, fountain);
    (doc, ids)
}

/// The square's grant: its box, with the bench, the tree, the kiosk and the lantern permitted.
pub fn square_grant(ids: &VillageSquare) -> Room {
    Room {
        frame: ids.square,
        min: [0.0; 3],
        max: [SQUARE_SIDE, SQUARE_HEIGHT, SQUARE_SIDE],
        assets: vec![ids.bench, ids.tree, ids.kiosk, ids.lantern],
    }
}

/// The fountain, kept where it is.
pub fn fountain(ids: &VillageSquare) -> Landmark {
    Landmark {
        slot: ids.fountain,
        size: FOUNTAIN,
    }
}

#[cfg(test)]
mod tests;
