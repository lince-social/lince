//! Model documents: part definitions, their placements in metres and the Records bound to them,
//! as the one store keeps them (architecture M1, stage 005b).
//!
//! A [`Document`] is pure data, like the desktop scene of this crate. Every change to it is one
//! [`DocOp`]. An op carries the state it expects beside the state it writes, so it applies only
//! while what it read still holds, and applying it returns its inverse, guarded the same way.
//! The store (`lince-journal`'s `model`) logs ops, hashes the document into a content-addressed
//! tree and recovers it; this module opens no file.
//!
//! Numbers (D02.5): a coordinate is computed with as an `f64` in the document's frame; the exact
//! decimal a person typed for it is kept beside it as provenance ([`Coordinate::typed`]).

use std::collections::BTreeMap;
use std::fmt;

use crate::model::Text;
use crate::pid::Pid;

/// The most definitions one placement's definition may require.
pub const MAX_REQUIRES: usize = 8;
/// The longest name or intrinsic text of a definition, in bytes.
pub const MAX_NAME: usize = 128;
/// The largest decimal scale kept: digits after the point.
pub const MAX_SCALE: u8 = 38;

/// An exact decimal as typed: `mantissa × 10^-scale`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Decimal {
    pub mantissa: i128,
    pub scale: u8,
}

impl Decimal {
    /// The nearest `f64`: the one rounding, from the decimal typed to the binary value.
    pub fn to_f64(self) -> f64 {
        self.mantissa as f64 / 10f64.powi(i32::from(self.scale))
    }

    /// The same value with `scale` digits after the point, when it has no more than that and
    /// fits.
    pub fn rescale(self, scale: u8) -> Option<Decimal> {
        if scale > MAX_SCALE {
            return None;
        }
        let mut mantissa = self.mantissa;
        if scale >= self.scale {
            for _ in self.scale..scale {
                mantissa = mantissa.checked_mul(10)?;
            }
        } else {
            for _ in scale..self.scale {
                if mantissa % 10 != 0 {
                    return None;
                }
                mantissa /= 10;
            }
        }
        Some(Decimal { mantissa, scale })
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.mantissa.unsigned_abs().to_string();
        let scale = usize::from(self.scale);
        let sign = if self.mantissa < 0 { "-" } else { "" };
        if scale == 0 {
            return write!(f, "{sign}{digits}");
        }
        let padded = format!("{digits:0>width$}", width = scale + 1);
        let (whole, fraction) = padded.split_at(padded.len() - scale);
        write!(f, "{sign}{whole}.{fraction}")
    }
}

/// One coordinate: the binary value computed with, and the decimal typed for it, if one was.
/// A value that came from a pointer has no typed decimal and is not presented as exact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coordinate {
    pub metres: f64,
    pub typed: Option<Decimal>,
}

impl Coordinate {
    /// A coordinate typed as `decimal`.
    pub fn typed(decimal: Decimal) -> Coordinate {
        Coordinate {
            metres: decimal.to_f64(),
            typed: Some(decimal),
        }
    }

    /// A binary coordinate with no typed provenance.
    pub fn binary(metres: f64) -> Coordinate {
        Coordinate {
            metres,
            typed: None,
        }
    }

    fn valid(&self) -> bool {
        self.metres.is_finite()
            && self
                .typed
                .is_none_or(|d| d.scale <= MAX_SCALE && d.to_f64() == self.metres)
    }
}

/// What a definition is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DefinitionKind {
    #[default]
    Part,
    Material {
        grade: Text,
    },
    Unit {
        symbol: Text,
    },
}

/// One revision of a part definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    /// The part this is a revision of: the identity it keeps across documents and revisions.
    pub part: Pid,
    pub name: Text,
    pub kind: DefinitionKind,
    /// The document that publishes it; `None`: this document.
    pub source: Option<Pid>,
    /// The definitions it requires, by key in this document, ascending.
    pub requires: Vec<Pid>,
    /// Kept out of what other documents may import.
    pub local_only: bool,
}

/// One placement of a definition in the document's root frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The key of its definition.
    pub definition: Pid,
    pub metres: [Coordinate; 3],
    /// The Record bound to it.
    pub record: Option<Pid>,
}

/// The link of one placement to a canvas item that is a member of a Room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasLink {
    pub slot: Pid,
    pub room: Pid,
    pub placement: Pid,
}

/// A model document: its identity, its definitions by key and its placements by slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub id: Pid,
    /// The root occurrence its placements are relative to.
    pub root: Pid,
    pub canvas: Option<CanvasLink>,
    pub definitions: BTreeMap<Pid, Definition>,
    pub placements: BTreeMap<Pid, Placement>,
}

impl Document {
    /// An empty document with fresh identities.
    pub fn new() -> Document {
        Document {
            id: Pid::generate(),
            root: Pid::generate(),
            canvas: None,
            definitions: BTreeMap::new(),
            placements: BTreeMap::new(),
        }
    }

    /// Checks every rule [`DocOp::apply`] keeps: the document as a whole, as an import or a
    /// recovery reads it.
    pub fn validate(&self) -> Result<(), DocError> {
        for (key, definition) in &self.definitions {
            check_definition(self, *key, definition)?;
        }
        for (slot, placement) in &self.placements {
            check_placement(self, *slot, placement)?;
        }
        if let Some(link) = &self.canvas {
            check_link(self, link)?;
        }
        Ok(())
    }

    /// Whether a placement or another definition uses the definition `key`.
    fn in_use(&self, key: Pid) -> bool {
        self.placements.values().any(|p| p.definition == key)
            || self.definitions.values().any(|d| d.requires.contains(&key))
    }
}

impl Default for Document {
    fn default() -> Self {
        Document::new()
    }
}

/// The generated document of fixture B45: `count` placements of `definitions` part
/// definitions in a square grid half a metre apart, each placement's coordinates typed.
pub fn grid(count: usize, definitions: usize) -> Document {
    let mut doc = Document::new();
    let keys: Vec<Pid> = (0..definitions.max(1))
        .map(|i| {
            let key = Pid::generate();
            doc.definitions.insert(
                key,
                Definition {
                    part: Pid::generate(),
                    name: Text::from(format!("Part {}", i + 1)),
                    kind: DefinitionKind::Part,
                    source: None,
                    requires: Vec::new(),
                    local_only: false,
                },
            );
            key
        })
        .collect();
    let side = (count as f64).sqrt().ceil().max(1.0) as usize;
    for i in 0..count {
        let half_metres = |n: usize| {
            Coordinate::typed(Decimal {
                mantissa: n as i128 * 5,
                scale: 1,
            })
        };
        doc.placements.insert(
            Pid::generate(),
            Placement {
                definition: keys[i % keys.len()],
                metres: [
                    half_metres(i % side),
                    Coordinate::binary(0.0),
                    half_metres(i / side),
                ],
                record: None,
            },
        );
    }
    doc
}

/// Why an op or a document was refused. The document is unchanged when an op fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocError {
    /// Something with this key exists already.
    Exists(Pid),
    /// Nothing has this key.
    Missing(Pid),
    /// The definition is still placed or required.
    InUse(Pid),
    /// What the op expected is not what the document holds: it changed since.
    Changed(Pid),
    /// A value is out of range, not finite or not well formed.
    Invalid(&'static str),
}

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocError::Exists(key) => write!(f, "{key} exists already"),
            DocError::Missing(key) => write!(f, "{key} is not in the document"),
            DocError::InUse(key) => write!(f, "definition {key} is still in use"),
            DocError::Changed(key) => write!(f, "{key} changed since the edit read it"),
            DocError::Invalid(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for DocError {}

fn valid_text(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_NAME
        && text.trim() == text
        && !text.chars().any(char::is_control)
}

fn check_definition(doc: &Document, key: Pid, definition: &Definition) -> Result<(), DocError> {
    let kind_valid = match &definition.kind {
        DefinitionKind::Part => true,
        DefinitionKind::Material { grade: text } | DefinitionKind::Unit { symbol: text } => {
            valid_text(text)
        }
    };
    if key.is_nil() || definition.part.is_nil() || !valid_text(&definition.name) || !kind_valid {
        return Err(DocError::Invalid(
            "a definition needs an identity, a name of 1 to 128 bytes and a valid kind",
        ));
    }
    if definition.source == Some(doc.id) {
        return Err(DocError::Invalid(
            "a definition of this document names no source",
        ));
    }
    if definition.requires.len() > MAX_REQUIRES
        || definition.requires.windows(2).any(|w| w[0] >= w[1])
        || definition.requires.contains(&key)
    {
        return Err(DocError::Invalid(
            "a definition requires at most eight others, in key order",
        ));
    }
    match definition
        .requires
        .iter()
        .find(|r| !doc.definitions.contains_key(r))
    {
        Some(missing) => Err(DocError::Missing(*missing)),
        None => Ok(()),
    }
}

fn check_coordinates(metres: &[Coordinate; 3]) -> Result<(), DocError> {
    if metres.iter().all(Coordinate::valid) {
        Ok(())
    } else {
        Err(DocError::Invalid(
            "coordinates are finite, and a typed decimal is the value it gives",
        ))
    }
}

fn check_placement(doc: &Document, slot: Pid, placement: &Placement) -> Result<(), DocError> {
    if slot.is_nil() || placement.record.is_some_and(Pid::is_nil) {
        return Err(DocError::Invalid("a placement needs an identity"));
    }
    if !doc.definitions.contains_key(&placement.definition) {
        return Err(DocError::Missing(placement.definition));
    }
    check_coordinates(&placement.metres)
}

fn check_link(doc: &Document, link: &CanvasLink) -> Result<(), DocError> {
    if link.room.is_nil() || link.placement.is_nil() || link.room == link.placement {
        return Err(DocError::Invalid(
            "a canvas link names a Room and another placement",
        ));
    }
    if doc.placements.contains_key(&link.slot) {
        Ok(())
    } else {
        Err(DocError::Missing(link.slot))
    }
}

/// One change to a model document. Each op names what it expects (`was`, `from`) beside what
/// it writes, so it is refused, not applied over a later change.
#[derive(Clone, Debug, PartialEq)]
pub enum DocOp {
    /// A new definition under `key`.
    Define { key: Pid, definition: Definition },
    /// Removes a definition no placement or definition uses; `was` is what it held.
    Undefine { key: Pid, was: Definition },
    /// A new placement in `slot`.
    Place { slot: Pid, placement: Placement },
    /// Removes a placement; `was` is what it held.
    Remove { slot: Pid, was: Placement },
    /// Moves a placement from `from` to `to`.
    Move {
        slot: Pid,
        from: [Coordinate; 3],
        to: [Coordinate; 3],
    },
    /// Binds a Record to a placement (`to`), or unbinds it (`None`).
    Bind {
        slot: Pid,
        from: Option<Pid>,
        to: Option<Pid>,
    },
    /// Links the document to a canvas item, or unlinks it.
    Link {
        from: Option<CanvasLink>,
        to: Option<CanvasLink>,
    },
}

impl DocOp {
    /// The placement this op writes, if it writes one.
    pub fn slot(&self) -> Option<Pid> {
        match self {
            DocOp::Place { slot, .. }
            | DocOp::Remove { slot, .. }
            | DocOp::Move { slot, .. }
            | DocOp::Bind { slot, .. } => Some(*slot),
            DocOp::Define { .. } | DocOp::Undefine { .. } | DocOp::Link { .. } => None,
        }
    }

    /// The definition this op writes, if it writes one.
    pub fn definition(&self) -> Option<Pid> {
        match self {
            DocOp::Define { key, .. } | DocOp::Undefine { key, .. } => Some(*key),
            _ => None,
        }
    }

    /// Applies the op to `doc` and returns its inverse; on an error `doc` is unchanged.
    pub fn apply(&self, doc: &mut Document) -> Result<DocOp, DocError> {
        match self {
            DocOp::Define { key, definition } => {
                if doc.definitions.contains_key(key) {
                    return Err(DocError::Exists(*key));
                }
                check_definition(doc, *key, definition)?;
                doc.definitions.insert(*key, definition.clone());
                Ok(DocOp::Undefine {
                    key: *key,
                    was: definition.clone(),
                })
            }
            DocOp::Undefine { key, was } => {
                match doc.definitions.get(key) {
                    None => return Err(DocError::Missing(*key)),
                    Some(held) if held != was => return Err(DocError::Changed(*key)),
                    Some(_) if doc.in_use(*key) => return Err(DocError::InUse(*key)),
                    Some(_) => {}
                }
                doc.definitions.remove(key);
                Ok(DocOp::Define {
                    key: *key,
                    definition: was.clone(),
                })
            }
            DocOp::Place { slot, placement } => {
                if doc.placements.contains_key(slot) {
                    return Err(DocError::Exists(*slot));
                }
                check_placement(doc, *slot, placement)?;
                doc.placements.insert(*slot, *placement);
                Ok(DocOp::Remove {
                    slot: *slot,
                    was: *placement,
                })
            }
            DocOp::Remove { slot, was } => {
                match doc.placements.get(slot) {
                    None => return Err(DocError::Missing(*slot)),
                    Some(held) if held != was => return Err(DocError::Changed(*slot)),
                    Some(_) if doc.canvas.is_some_and(|l| l.slot == *slot) => {
                        return Err(DocError::InUse(*slot));
                    }
                    Some(_) => {}
                }
                doc.placements.remove(slot);
                Ok(DocOp::Place {
                    slot: *slot,
                    placement: *was,
                })
            }
            DocOp::Move { slot, from, to } => {
                check_coordinates(to)?;
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(*slot))?;
                if placement.metres != *from {
                    return Err(DocError::Changed(*slot));
                }
                placement.metres = *to;
                Ok(DocOp::Move {
                    slot: *slot,
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Bind { slot, from, to } => {
                if to.is_some_and(Pid::is_nil) {
                    return Err(DocError::Invalid("a Record binding needs an identity"));
                }
                let placement = doc
                    .placements
                    .get_mut(slot)
                    .ok_or(DocError::Missing(*slot))?;
                if placement.record != *from {
                    return Err(DocError::Changed(*slot));
                }
                placement.record = *to;
                Ok(DocOp::Bind {
                    slot: *slot,
                    from: *to,
                    to: *from,
                })
            }
            DocOp::Link { from, to } => {
                if doc.canvas != *from {
                    return Err(DocError::Changed(doc.id));
                }
                if let Some(link) = to {
                    check_link(doc, link)?;
                }
                doc.canvas = *to;
                Ok(DocOp::Link {
                    from: *to,
                    to: *from,
                })
            }
        }
    }
}

/// Applies `ops` in order as one unit: all of them, or none when one is refused. Returns the
/// inverses, in the order that undoes them (last op's first).
pub fn apply_all(doc: &mut Document, ops: &[DocOp]) -> Result<Vec<DocOp>, (usize, DocError)> {
    let mut inverses = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        match op.apply(doc) {
            Ok(inverse) => inverses.push(inverse),
            Err(e) => {
                for inverse in inverses.iter().rev() {
                    // An inverse applies to the state its op just left: it cannot be refused.
                    let _ = inverse.apply(doc);
                }
                return Err((i, e));
            }
        }
    }
    inverses.reverse();
    Ok(inverses)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str) -> Definition {
        Definition {
            part: Pid::generate(),
            name: Text::from(name),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
        }
    }

    fn at(x: i128, scale: u8) -> [Coordinate; 3] {
        [
            Coordinate::typed(Decimal { mantissa: x, scale }),
            Coordinate::binary(0.0),
            Coordinate::binary(0.0),
        ]
    }

    #[test]
    fn decimals_read_as_typed() {
        let d = |mantissa, scale| Decimal { mantissa, scale }.to_string();
        assert_eq!(d(0, 0), "0");
        assert_eq!(d(125, 3), "0.125");
        assert_eq!(d(-2, 3), "-0.002");
        assert_eq!(d(-1250, 3), "-1.250");
        assert_eq!(d(42, 0), "42");
        let typed = Decimal {
            mantissa: 125,
            scale: 2,
        };
        assert_eq!(
            typed.rescale(3),
            Some(Decimal {
                mantissa: 1250,
                scale: 3
            })
        );
        assert_eq!(typed.rescale(1), None);
        assert_eq!(typed.to_f64(), 1.25);
    }

    #[test]
    fn every_op_returns_the_inverse_that_restores_the_document() {
        let mut doc = Document::new();
        let screw = Pid::generate();
        let slot = Pid::generate();
        let ops = [
            DocOp::Define {
                key: screw,
                definition: part("Screw"),
            },
            DocOp::Place {
                slot,
                placement: Placement {
                    definition: screw,
                    metres: at(0, 0),
                    record: None,
                },
            },
            DocOp::Move {
                slot,
                from: at(0, 0),
                to: at(125, 3),
            },
            DocOp::Bind {
                slot,
                from: None,
                to: Some(Pid::generate()),
            },
        ];
        let before = doc.clone();
        let inverses = apply_all(&mut doc, &ops).expect("applies");
        assert_eq!(doc.placements[&slot].metres, at(125, 3));
        assert!(doc.validate().is_ok());
        apply_all(&mut doc, &inverses).expect("the inverses apply");
        assert_eq!(doc, before);
    }

    #[test]
    fn a_stale_op_is_refused_and_a_refused_unit_changes_nothing() {
        let mut doc = grid(4, 2);
        let slot = *doc.placements.keys().next().expect("a placement");
        let metres = doc.placements[&slot].metres;
        let before = doc.clone();
        let stale = DocOp::Move {
            slot,
            from: at(7, 0),
            to: at(8, 0),
        };
        assert_eq!(stale.apply(&mut doc), Err(DocError::Changed(slot)));
        let unit = [
            DocOp::Move {
                slot,
                from: metres,
                to: at(1, 0),
            },
            stale,
        ];
        assert!(matches!(apply_all(&mut doc, &unit), Err((1, _))));
        assert_eq!(doc, before, "the first move was rolled back");
        let used = doc.placements[&slot].definition;
        let was = doc.definitions[&used].clone();
        assert_eq!(
            DocOp::Undefine { key: used, was }.apply(&mut doc),
            Err(DocError::InUse(used))
        );
    }

    #[test]
    fn the_grid_has_its_count_and_is_valid() {
        let doc = grid(10_000, 100);
        assert_eq!(doc.placements.len(), 10_000);
        assert_eq!(doc.definitions.len(), 100);
        assert!(doc.validate().is_ok());
    }
}
