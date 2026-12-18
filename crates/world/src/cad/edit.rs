//! A change to a part, proposed and previewed before it is accepted (Ailuros 04, **New part**).
//!
//! A part editor never edits the accepted [`History`] in place. Each operation a builder takes —
//! add a datum plane, constrain a sketch on a chosen plane, extrude it, cut a hole, hold a face in
//! the assembly, edit a dimension in the feature list — is one [`Change`]. [`preview`] applies it
//! to a copy and evaluates the copy, and the [`Preview`] answers before anything is accepted:
//!
//! - **failed constraints**: every feature of the copy that fails, why, and the features that
//!   depend on it ([`Failure`]);
//! - **dependent mounts**: each place the part is fastened or held — every hole, where a screw or
//!   a mate lands, and the face held in the assembly frame — and whether the change keeps it,
//!   moves it (in the part's frame and in the assembly frame), adds it, or would lose it because
//!   the feature it hangs on fails ([`MountChange`]);
//! - the body's volume before and after.
//!
//! A preview with a failure is not acceptable ([`Preview::acceptable`]): the accepted history and
//! its solid stay exactly as they were, and the copy is thrown away.
//!
//! **Removing a referenced edge or face** ([`Change::Remove`]) is never silent. Its preview lists
//! the repair choices every dependent feature needs ([`Preview::repairs`]) and is not acceptable
//! until each dependent has one: retarget it to another reference of the same role, or suppress
//! it. Nothing is renumbered, so taking the accepted change back (the project's Undo) recovers
//! every original feature identity.
//!
//! **Drawing on a plane** ([`Change::Drawing`], then one [`Change::Draw`] per command) keeps the
//! drawing where its constraints put it. A command that leaves its constraints contradicting or
//! repeating one another fails its preview by naming the set, and [`Preview::sketch_repairs`]
//! lists the constraints whose suppression repairs it; choosing one previews the same command
//! with it suppressed. A suppressed constraint is kept, so `restore kN` or the project's Undo
//! takes the repair back.
//!
//! [`propose`] refuses a change the part cannot take at all — a plane that is not a plane, a
//! parameter the feature never reads, a number in the wrong unit, a second body — by name, before
//! any evaluation. A refusal changes nothing.

use std::fmt;

use super::history::{
    Built, Error, Failure, FeatureId, FeatureKind, History, Parameter, Placement, Rebuilds,
    Reference, Repair, RepairChoice, apply as apply_repair, describe as describe_failures,
    evaluate, on_face, remove_reference, role, valid_name,
};
use super::sketch::{self, Op};

/// The faces of the body a hole may start on.
pub const HOLE_FACES: [&str; 2] = ["top", "bottom"];
/// The faces of the body that may be held in the assembly frame.
pub const HELD_FACES: [&str; 6] = ["bottom", "top", "left", "right", "front", "back"];
/// The vertical edges of the body a chamfer may break.
pub const CHAMFER_EDGES: [&str; 4] = ["left-front", "left-back", "right-front", "right-back"];

/// One operation of the part editor.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A datum plane parallel to the part's base, `offset` above it (millimetres).
    Plane { offset: Parameter },
    /// The part's rectangular profile on the chosen datum `plane`, constrained by its `width` and
    /// `depth` and centred on the part's axis, so it is symmetric about both and has no freedom
    /// left once the two distances are given.
    Sketch {
        plane: FeatureId,
        width: Parameter,
        depth: Parameter,
    },
    /// The part's body: the sketch's profile extruded `height` up from its plane.
    Extrude { height: Parameter },
    /// A round through hole drilled into the body's `face` (`top` or `bottom`), its centre at
    /// (`x`, `y`) in the part's frame.
    Hole {
        face: String,
        diameter: Parameter,
        x: Parameter,
        y: Parameter,
    },
    /// One face of the body held at a coordinate of the assembly frame (millimetres).
    Hold { face: String, at_mm: [f64; 3] },
    /// One parameter of one feature in the list set to a number with its unit, or to the name of
    /// a dimension that drives it.
    Parameter {
        feature: FeatureId,
        name: String,
        value: Parameter,
    },
    /// A named dimension of the part set to a number with its unit, created when it is new. Every
    /// parameter that names it follows it.
    Dimension { name: String, value: Parameter },
    /// A chamfer of `distance` on one vertical `edge` of the body (`left-front`, …).
    Chamfer { edge: String, distance: Parameter },
    /// `reference` removed from the part, with the repair chosen for each feature that depended
    /// on it. Acceptable only once every dependent has one.
    Remove {
        reference: Reference,
        repairs: Vec<RepairChoice>,
    },
    /// An empty drawing on the chosen datum `plane`, to draw lines, arcs and circles on.
    Drawing { plane: FeatureId },
    /// One edit of the drawing feature `drawing`, with the constraints chosen as repairs
    /// suppressed (0-based) when the edit makes its constraints conflict.
    Draw {
        drawing: FeatureId,
        op: Op,
        suppress: Vec<usize>,
    },
    /// A solid feature as a builder types it ([`parse_solid`]): a named datum, an extrusion or
    /// revolution of a drawing, a Boolean of two bodies, a hole, round, chamfer, shell, pattern
    /// or mirror on any body, a section, a sheet or a flange. Named `name` when one is given.
    Feature {
        kind: FeatureKind,
        inputs: Vec<Reference>,
        parameters: std::collections::BTreeMap<String, Parameter>,
        name: Option<String>,
    },
    /// The name of a feature set or changed. References stay by identity.
    Name { feature: FeatureId, name: String },
    /// A feature suppressed (`suppressed`) or restored. Its dependents fail by naming it until it
    /// is restored or they are repaired.
    Suppress { feature: FeatureId, suppressed: bool },
    /// A feature moved in the order: before `before`, or to the end when `None`. A feature that
    /// then reads one after it fails by saying so.
    Reorder {
        feature: FeatureId,
        before: Option<FeatureId>,
    },
    /// `change` made, its new features placed before `before` instead of at the end.
    Insert {
        before: FeatureId,
        change: Box<Change>,
    },
    /// The builder's choice among the descendants of a split face, journaled in
    /// [`History::choices`]: a point on the chosen descendant, or `None` to clear it.
    Choose {
        reference: Reference,
        at_mm: Option<[f64; 3]>,
    },
    /// A foreign solid read from a STEP file, added as a new base body named `name`
    /// ([`FeatureKind::Import`]) that later features build on.
    Import {
        name: String,
        imported: super::exchange::Imported,
    },
    /// A new version of the file the import `feature` read: its record replaced under the same
    /// identity, so every later feature stays on it and is rebuilt against the new solid.
    Reimport {
        feature: FeatureId,
        imported: super::exchange::Imported,
    },
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Change::Feature {
                kind,
                inputs,
                parameters,
                name,
            } => {
                write!(f, "add a {}", kind.word())?;
                if let Some(name) = name {
                    write!(f, " named {name}")?;
                }
                if !inputs.is_empty() {
                    let on: Vec<String> = inputs.iter().map(|r| r.to_string()).collect();
                    write!(f, " on {}", on.join(", "))?;
                }
                for (key, p) in parameters {
                    write!(f, " · {key} {}", shown(p))?;
                }
                Ok(())
            }
            Change::Name { feature, name } => write!(f, "name {feature} {name}"),
            Change::Import { name, imported } => write!(
                f,
                "import {} (version {}) as the body {name}",
                imported.file,
                &imported.sha256[..12.min(imported.sha256.len())]
            ),
            Change::Reimport { feature, imported } => write!(
                f,
                "import version {} of {} into {feature}",
                &imported.sha256[..12.min(imported.sha256.len())],
                imported.file
            ),
            Change::Suppress {
                feature,
                suppressed: true,
            } => write!(f, "suppress {feature}"),
            Change::Suppress { feature, .. } => write!(f, "restore {feature}"),
            Change::Reorder {
                feature,
                before: Some(before),
            } => write!(f, "move {feature} before {before}"),
            Change::Reorder { feature, .. } => write!(f, "move {feature} to the end"),
            Change::Insert { before, change } => write!(f, "insert before {before}: {change}"),
            Change::Choose {
                reference,
                at_mm: Some(at),
            } => write!(f, "choose the descendant of {reference} at {} mm", point(*at)),
            Change::Choose { reference, .. } => write!(f, "clear the choice for {reference}"),
            Change::Plane { offset } => write!(
                f,
                "add a plane {} {} above the base",
                offset.text, offset.unit
            ),
            Change::Sketch {
                plane,
                width,
                depth,
            } => write!(
                f,
                "constrain a {} × {} {} sketch on plane {}",
                width.text, depth.text, width.unit, plane.0
            ),
            Change::Extrude { height } => {
                write!(f, "extrude the sketch {} {}", height.text, height.unit)
            }
            Change::Hole {
                face,
                diameter,
                x,
                y,
            } => write!(
                f,
                "cut a Ø{} {} hole in the {face} face at ({}, {}) {}",
                diameter.text, diameter.unit, x.text, y.text, x.unit
            ),
            Change::Hold { face, at_mm } => write!(
                f,
                "hold the {face} face at ({}, {}, {}) mm",
                number(at_mm[0]),
                number(at_mm[1]),
                number(at_mm[2])
            ),
            Change::Parameter {
                feature,
                name,
                value,
            } => write!(f, "set {name} of {feature} to {}", shown(value)),
            Change::Dimension { name, value } => {
                write!(f, "set dimension {name} to {}", shown(value))
            }
            Change::Chamfer { edge, distance } => write!(
                f,
                "chamfer the {edge} edge {} {}",
                distance.text, distance.unit
            ),
            Change::Remove { reference, repairs } if repairs.is_empty() => {
                write!(f, "remove {reference}")
            }
            Change::Remove { reference, repairs } => write!(
                f,
                "remove {reference} · repair: {}",
                repairs.iter().map(repair_text).collect::<Vec<_>>().join(" and ")
            ),
            Change::Drawing { plane } => write!(f, "start a drawing on plane {}", plane.0),
            Change::Draw {
                drawing,
                op,
                suppress,
            } => {
                write!(f, "{op} in drawing {}", drawing.0)?;
                for k in suppress {
                    write!(f, " · repair: suppress k{}", k + 1)?;
                }
                Ok(())
            }
        }
    }
}

/// A repair choice as a builder reads and types it: `suppress feature 5` or
/// `retarget feature 5 to 3/edge:right-front`.
pub fn repair_text(choice: &RepairChoice) -> String {
    match choice {
        RepairChoice::Suppress { feature } => format!("suppress {feature}"),
        RepairChoice::Retarget { feature, to, .. } => format!("retarget {feature} to {to}"),
    }
}

/// One feature edit as a builder types it: `2/width_mm=100 mm` sets a parameter of feature 2 (the
/// unit suffix may be left off the name, `2/width=100`), and `width_mm=100 mm` sets a named
/// dimension of the part, in the unit it already has, millimetres when it is new. The value is
/// read in the parameter's own unit: a number in another unit is refused, never converted.
pub fn parse_edit(history: &History, text: &str) -> Result<Change, Error> {
    let refuse = || Error::Refused {
        reason: format!(
            "{:?} is not a feature edit: type 2/width_mm=100 mm or width_mm=100 mm",
            text.trim()
        ),
    };
    let (target, value) = text.split_once('=').ok_or_else(refuse)?;
    match target.split_once('/') {
        Some((id, name)) => {
            let feature = FeatureId(id.trim().parse::<u32>().map_err(|_| refuse())?);
            let kind = history
                .feature(feature)
                .ok_or_else(|| Error::Unknown {
                    what: format!("{feature}"),
                })?
                .kind;
            let (canonical, unit) = kind.parameter(name).ok_or_else(|| Error::Parameter {
                feature,
                name: name.trim().to_owned(),
                reason: format!(
                    "a {} has no such parameter; it takes {}",
                    kind.word(),
                    kind.parameters()
                        .iter()
                        .map(|(n, _)| *n)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })?;
            Ok(Change::Parameter {
                feature,
                name: canonical.to_owned(),
                value: Parameter::typed(value, unit)?,
            })
        }
        None => {
            let name = target.trim();
            let unit = history
                .parameters
                .get(name)
                .map_or("mm", |p| p.unit.as_str());
            Ok(Change::Dimension {
                name: name.to_owned(),
                value: Parameter::typed(value, unit)?,
            })
        }
    }
}

/// A reference as a builder types it, exactly as the editor shows it: `3/edge:left-front`.
pub fn parse_reference(text: &str) -> Result<Reference, Error> {
    let text = text.trim();
    let refuse = || Error::Refused {
        reason: format!(
            "{text:?} is not a reference: type it as the part shows it, such as 3/edge:left-front"
        ),
    };
    let (feature, rest) = text.split_once('/').ok_or_else(refuse)?;
    let (kind, tag) = rest.split_once(':').ok_or_else(refuse)?;
    let feature = feature.trim().parse::<u32>().map_err(|_| refuse())?;
    let role = role(kind.trim()).ok_or_else(refuse)?;
    let tag = tag.trim();
    if tag.is_empty() {
        return Err(refuse());
    }
    Ok(Reference::new(FeatureId(feature), role, tag))
}

/// A part history to start a new part from: a name and its base datum plane at z = 0, so a
/// builder can choose a plane before anything else.
pub fn new_part(name: &str) -> Result<History, Error> {
    let mut history = History {
        name: Some(name.to_owned()),
        ..History::default()
    };
    history.push(
        FeatureKind::Plane,
        Vec::new(),
        [("offset_mm".to_owned(), Parameter::of(0., "mm")?)]
            .into_iter()
            .collect(),
    )?;
    Ok(history)
}

/// `history` with `change` applied, without evaluating it. A change the part cannot take is
/// refused by name and nothing is changed.
pub fn propose(history: &History, change: &Change) -> Result<History, Error> {
    let mut next = history.clone();
    match change {
        Change::Feature {
            kind,
            inputs,
            parameters,
            name,
        } => {
            if !SOLID_KINDS.contains(kind) {
                return Err(Error::Refused {
                    reason: format!(
                        "a {} is added with its own control, not as a solid feature",
                        kind.word()
                    ),
                });
            }
            for (key, value) in parameters {
                unit_of(*kind, key, value)?;
            }
            if let Some(name) = name {
                check_name(history, None, name)?;
            }
            let id = next.push(*kind, inputs.clone(), parameters.clone())?;
            if let Some(name) = name {
                next.names.insert(id, name.clone());
            }
        }
        Change::Suppress {
            feature,
            suppressed,
        } => {
            let f = next.feature_mut(*feature).ok_or_else(|| Error::Unknown {
                what: format!("{feature}"),
            })?;
            if f.suppressed == *suppressed {
                return Err(Error::Refused {
                    reason: format!(
                        "{feature} is already {}",
                        if *suppressed { "suppressed" } else { "live" }
                    ),
                });
            }
            f.suppressed = *suppressed;
        }
        Change::Reorder { feature, before } => {
            if *before == Some(*feature) {
                return Err(Error::Refused {
                    reason: format!("{feature} cannot move before itself"),
                });
            }
            let at = position(&next, *feature)?;
            let moved = next.features.remove(at);
            let to = match before {
                Some(b) => position(&next, *b)?,
                None => next.features.len(),
            };
            next.features.insert(to, moved);
            if next.features == history.features {
                return Err(Error::Refused {
                    reason: format!("{feature} is already there"),
                });
            }
        }
        Change::Insert { before, change } => {
            if matches!(**change, Change::Insert { .. } | Change::Reorder { .. }) {
                return Err(Error::Refused {
                    reason: "an insertion places one new feature".into(),
                });
            }
            position(history, *before)?;
            let made = propose(history, change)?;
            let old: std::collections::BTreeSet<FeatureId> =
                history.features.iter().map(|f| f.id).collect();
            let (new, mut kept): (Vec<_>, Vec<_>) =
                made.features.iter().cloned().partition(|f| !old.contains(&f.id));
            if new.is_empty() {
                return Err(Error::Refused {
                    reason: format!("{change} adds no feature to insert"),
                });
            }
            let to = kept
                .iter()
                .position(|f| f.id == *before)
                .ok_or_else(|| Error::Unknown {
                    what: format!("{before}"),
                })?;
            kept.splice(to..to, new);
            next = History {
                features: kept,
                ..made
            };
        }
        Change::Choose { reference, at_mm } => match at_mm {
            None => {
                if next.choices.remove(reference).is_none() {
                    return Err(Error::Refused {
                        reason: format!("no choice is journaled for {reference}"),
                    });
                }
            }
            Some(at) => {
                let built = evaluate(history).map_err(|failures| Error::Refused {
                    reason: format!(
                        "the accepted part fails, so no face can be chosen: {}",
                        describe_failures(&failures)
                    ),
                })?;
                let (Some(frame), Some(outline)) =
                    (built.frames.get(reference), built.outlines.get(reference))
                else {
                    return Err(Error::Refused {
                        reason: format!("{reference} is not a planar face the part watches"),
                    });
                };
                if reference.role != "face" || !on_face(frame, outline, *at) {
                    return Err(Error::Refused {
                        reason: format!(
                            "{} does not lie on {reference} as it was made",
                            point(*at)
                        ),
                    });
                }
                next.choices.insert(reference.clone(), *at);
            }
        },
        Change::Name { feature, name } => {
            if history.feature(*feature).is_none() {
                return Err(Error::Unknown {
                    what: format!("{feature}"),
                });
            }
            check_name(history, Some(*feature), name)?;
            next.names.insert(*feature, name.clone());
        }
        Change::Import { name, imported } => {
            imported
                .check()
                .map_err(|reason| Error::Refused { reason })?;
            check_name(history, None, name)?;
            let id = next.push(FeatureKind::Import, Vec::new(), Default::default())?;
            next.names.insert(id, name.clone());
            next.imports.insert(id, imported.clone());
        }
        Change::Reimport { feature, imported } => {
            imported
                .check()
                .map_err(|reason| Error::Refused { reason })?;
            if history.feature(*feature).map(|f| f.kind) != Some(FeatureKind::Import) {
                return Err(Error::Refused {
                    reason: format!("{feature} is not an import"),
                });
            }
            match history.imports.get(feature) {
                Some(old) if old.file != imported.file => {
                    return Err(Error::Refused {
                        reason: format!(
                            "{feature} imports {}, not {}: import another file as a new body",
                            old.file, imported.file
                        ),
                    });
                }
                Some(old) if old == imported => {
                    return Err(Error::Refused {
                        reason: format!("{feature} already holds this version of {}", old.file),
                    });
                }
                _ => {}
            }
            next.imports.insert(*feature, imported.clone());
        }
        Change::Plane { offset } => {
            unit_of(FeatureKind::Plane, "offset_mm", offset)?;
            next.push(
                FeatureKind::Plane,
                Vec::new(),
                [("offset_mm".to_owned(), offset.clone())].into_iter().collect(),
            )?;
        }
        Change::Sketch {
            plane,
            width,
            depth,
        } => {
            let chosen = live(history, *plane).ok_or_else(|| Error::Unknown {
                what: format!("plane {}", plane.0),
            })?;
            if chosen.kind != FeatureKind::Plane {
                return Err(Error::Refused {
                    reason: format!(
                        "{plane} is a {}, not a plane: choose one of the part's planes",
                        chosen.kind.word()
                    ),
                });
            }
            if let Some(sketch) = only(history, FeatureKind::Sketch) {
                return Err(Error::Refused {
                    reason: format!(
                        "the part already has its sketch ({sketch}): edit its width_mm or \
                         depth_mm in the feature list"
                    ),
                });
            }
            unit_of(FeatureKind::Sketch, "width_mm", width)?;
            unit_of(FeatureKind::Sketch, "depth_mm", depth)?;
            next.push(
                FeatureKind::Sketch,
                vec![Reference::new(*plane, "plane", "base")],
                [
                    ("width_mm".to_owned(), width.clone()),
                    ("depth_mm".to_owned(), depth.clone()),
                ]
                .into_iter()
                .collect(),
            )?;
        }
        Change::Extrude { height } => {
            let sketch = only(history, FeatureKind::Sketch).ok_or_else(|| Error::Refused {
                reason: "there is no sketch to extrude: choose a plane and constrain a sketch first"
                    .into(),
            })?;
            if let Some(body) = only(history, FeatureKind::Extrude) {
                return Err(Error::Refused {
                    reason: format!(
                        "the part already has its body ({body}): edit its height_mm in the \
                         feature list. One part holds one body here."
                    ),
                });
            }
            unit_of(FeatureKind::Extrude, "height_mm", height)?;
            next.push(
                FeatureKind::Extrude,
                vec![Reference::new(sketch, "face", "profile")],
                [("height_mm".to_owned(), height.clone())].into_iter().collect(),
            )?;
        }
        Change::Hole {
            face,
            diameter,
            x,
            y,
        } => {
            let body = body_of(history)?;
            let face = face.trim();
            if !HOLE_FACES.contains(&face) {
                return Err(Error::Refused {
                    reason: format!(
                        "a hole starts on the {} face, not on {face}",
                        HOLE_FACES.join(" or the ")
                    ),
                });
            }
            unit_of(FeatureKind::Hole, "diameter_mm", diameter)?;
            unit_of(FeatureKind::Hole, "x_mm", x)?;
            unit_of(FeatureKind::Hole, "y_mm", y)?;
            next.push(
                FeatureKind::Hole,
                vec![Reference::new(body, "face", face)],
                [
                    ("diameter_mm".to_owned(), diameter.clone()),
                    ("x_mm".to_owned(), x.clone()),
                    ("y_mm".to_owned(), y.clone()),
                ]
                .into_iter()
                .collect(),
            )?;
        }
        Change::Hold { face, at_mm } => {
            let body = body_of(history)?;
            let face = face.trim();
            if !HELD_FACES.contains(&face) {
                return Err(Error::Refused {
                    reason: format!(
                        "the held face is one of {}, not {face}",
                        HELD_FACES.join(", ")
                    ),
                });
            }
            if at_mm.iter().any(|v| !v.is_finite()) {
                return Err(Error::Refused {
                    reason: "the held position needs three finite coordinates in mm".into(),
                });
            }
            next.placement = Some(Placement {
                datum: Reference::new(body, "face", face),
                at_mm: *at_mm,
            });
        }
        Change::Parameter {
            feature,
            name,
            value,
        } => {
            let kind = history
                .feature(*feature)
                .ok_or_else(|| Error::Unknown {
                    what: format!("{feature}"),
                })?
                .kind;
            let (canonical, unit) = kind.parameter(name).ok_or_else(|| Error::Parameter {
                feature: *feature,
                name: name.trim().to_owned(),
                reason: format!(
                    "a {} has no such parameter; it takes {}",
                    kind.word(),
                    kind.parameters()
                        .iter()
                        .map(|(n, _)| *n)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })?;
            unit_of(kind, canonical, value)?;
            if let Some(f) = next.feature_mut(*feature) {
                f.parameters.insert(canonical.to_owned(), value.clone());
            }
        }
        Change::Dimension { name, value } => {
            let name = name.trim();
            let plain = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !plain {
                return Err(Error::Refused {
                    reason: format!(
                        "a dimension's name is letters, digits and underscores starting with a \
                         letter, not {name:?}"
                    ),
                });
            }
            if let Some(other) = value.drives() {
                return Err(Error::Refused {
                    reason: format!(
                        "dimension {name} needs a number with its unit, not the name {other}"
                    ),
                });
            }
            next.parameters.insert(name.to_owned(), value.clone());
        }
        Change::Chamfer { edge, distance } => {
            let body = body_of(history)?;
            let edge = edge.trim();
            if !CHAMFER_EDGES.contains(&edge) {
                return Err(Error::Refused {
                    reason: format!(
                        "a chamfer breaks one vertical edge, {}, not {edge}",
                        CHAMFER_EDGES.join(", ")
                    ),
                });
            }
            unit_of(FeatureKind::Chamfer, "distance_mm", distance)?;
            next.push(
                FeatureKind::Chamfer,
                vec![Reference::new(body, "edge", edge)],
                [("distance_mm".to_owned(), distance.clone())]
                    .into_iter()
                    .collect(),
            )?;
        }
        Change::Remove { reference, repairs } => {
            let offered = match remove_reference(&mut next, reference) {
                Repair::Choices(offered) => offered,
                Repair::Impossible(reason) => return Err(Error::Refused { reason }),
            };
            let mut repaired = std::collections::BTreeSet::new();
            for choice in repairs {
                if !offered.contains(choice) {
                    return Err(Error::Refused {
                        reason: format!(
                            "{} is not one of the repairs removing {reference} offers",
                            repair_text(choice)
                        ),
                    });
                }
                if !repaired.insert(choice.feature()) {
                    return Err(Error::Refused {
                        reason: format!("{} has more than one repair chosen", choice.feature()),
                    });
                }
                apply_repair(&mut next, choice)?;
            }
        }
        Change::Drawing { plane } => {
            let chosen = live(history, *plane).ok_or_else(|| Error::Unknown {
                what: format!("plane {}", plane.0),
            })?;
            if !matches!(chosen.kind, FeatureKind::Plane | FeatureKind::DatumPlane) {
                return Err(Error::Refused {
                    reason: format!(
                        "{plane} is a {}, not a plane: choose one of the part's planes",
                        chosen.kind.word()
                    ),
                });
            }
            let id = next.push(
                FeatureKind::Drawing,
                vec![Reference::new(*plane, "plane", "base")],
                Default::default(),
            )?;
            next.drawings.insert(id, sketch::Drawing::default());
        }
        Change::Draw {
            drawing,
            op,
            suppress,
        } => {
            match live(history, *drawing) {
                Some(f) if f.kind == FeatureKind::Drawing => {}
                Some(f) => {
                    return Err(Error::Refused {
                        reason: format!("{drawing} is a {}, not a drawing", f.kind.word()),
                    });
                }
                None => {
                    return Err(Error::Unknown {
                        what: format!("drawing {}", drawing.0),
                    });
                }
            }
            let before = history.drawings.get(drawing).cloned().unwrap_or_default();
            let mut after = before
                .apply(op)
                .map_err(|reason| Error::Refused { reason })?;
            for k in suppress {
                after = after
                    .apply(&Op::Suppress(*k))
                    .map_err(|reason| Error::Refused { reason })?;
            }
            // A drawing whose constraints hold is kept where they put it, so the next edit starts
            // from there; one that conflicts is kept as drawn, and its preview fails.
            if let Ok(analysis) = sketch::analyse(&after, &|p: &Parameter, unit: &str| {
                drawing_value(history, p, unit)
            })
                && analysis.conflict.is_none()
            {
                after = after.settled(&analysis);
            }
            next.drawings.insert(*drawing, after);
        }
    }
    Ok(next)
}

/// Where `feature` stands in the order.
fn position(history: &History, feature: FeatureId) -> Result<usize, Error> {
    history
        .features
        .iter()
        .position(|f| f.id == feature)
        .ok_or_else(|| Error::Unknown {
            what: format!("{feature}"),
        })
}

/// The help `Feature order` shows: what [`parse_order`] reads.
pub const ORDER_HELP: &str = "Type one of: suppress FEATURE · restore FEATURE · move FEATURE \
     before FEATURE · move FEATURE to end · insert before FEATURE SOLID-COMMAND";

/// One change to the order of the features as a builder types it ([`ORDER_HELP`]), features by
/// number or name: suppress or restore one, move one before another or to the end, or insert a
/// solid command ([`parse_solid`]) before a feature instead of at the end.
pub fn parse_order(history: &History, text: &str) -> Result<Change, Error> {
    let refuse = || Error::Refused {
        reason: ORDER_HELP.to_owned(),
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        [verb @ ("suppress" | "restore"), feature] => Ok(Change::Suppress {
            feature: feature_named(history, feature)?,
            suppressed: *verb == "suppress",
        }),
        ["move", feature, "before", before] => Ok(Change::Reorder {
            feature: feature_named(history, feature)?,
            before: Some(feature_named(history, before)?),
        }),
        ["move", feature, "to", "end"] => Ok(Change::Reorder {
            feature: feature_named(history, feature)?,
            before: None,
        }),
        ["insert", "before", before, rest @ ..] if !rest.is_empty() => Ok(Change::Insert {
            before: feature_named(history, before)?,
            change: Box::new(parse_solid(history, &rest.join(" "))?),
        }),
        _ => Err(refuse()),
    }
}

/// A drawing's value in `unit`: its own number, or the part dimension it names.
pub fn drawing_value(history: &History, p: &Parameter, unit: &str) -> Result<f64, String> {
    let (value, found) = match p.drives() {
        None => (p.value, p.unit.as_str()),
        Some(name) => {
            let g = history
                .parameters
                .get(name)
                .ok_or_else(|| format!("{} names the unknown dimension {name}", p.text))?;
            (g.value, g.unit.as_str())
        }
    };
    if found != unit {
        return Err(format!("{} is in {found}, not {unit}", p.text));
    }
    Ok(value)
}

/// The constraints whose suppression would let a [`Change::Draw`] be accepted: the repairs of the
/// conflict the edit leaves in its drawing, less those already chosen. Empty for any other change.
pub fn sketch_repairs(candidate: &History, change: &Change) -> Vec<usize> {
    let Change::Draw {
        drawing, suppress, ..
    } = change
    else {
        return Vec::new();
    };
    let Some(d) = candidate.drawings.get(drawing) else {
        return Vec::new();
    };
    match sketch::analyse(d, &|p: &Parameter, unit: &str| drawing_value(candidate, p, unit)) {
        Ok(analysis) => analysis
            .conflict
            .map(|c| {
                c.repairs
                    .into_iter()
                    .filter(|k| !suppress.contains(k))
                    .collect()
            })
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// The repair choices `change` still needs before it can be accepted: for a removal, every
/// choice offered for a dependent that has none chosen yet; for any other change, none.
pub fn repairs_needed(history: &History, change: &Change) -> Vec<RepairChoice> {
    let Change::Remove { reference, repairs } = change else {
        return Vec::new();
    };
    let mut probe = history.clone();
    match remove_reference(&mut probe, reference) {
        Repair::Choices(offered) => offered
            .into_iter()
            .filter(|c| !repairs.iter().any(|r| r.feature() == c.feature()))
            .collect(),
        Repair::Impossible(_) => Vec::new(),
    }
}

/// Where the part is fastened or held: a hole or the face held in the assembly frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    /// The persistent reference the mount hangs on.
    pub reference: Reference,
    /// What it is, as a builder reads it: `hole Ø10 mm` or `held left face`.
    pub what: String,
    /// Its representative point in the part's own frame, millimetres.
    pub local_mm: [f64; 3],
    /// The same point in the assembly frame, millimetres.
    pub assembly_mm: [f64; 3],
}

impl fmt::Display for Mount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} · local {} mm · assembly {} mm",
            self.what,
            self.reference,
            point(self.local_mm),
            point(self.assembly_mm)
        )
    }
}

/// Every mount of an evaluated part: each hole at its axis' mid height, then the held face.
pub fn mounts(history: &History, built: &Built) -> Vec<Mount> {
    let mut out = Vec::new();
    for hole in &built.solid.holes {
        let Some(local) = built.anchor_mm(&hole.reference) else {
            continue;
        };
        out.push(Mount {
            reference: hole.reference.clone(),
            what: format!("hole Ø{} mm", number(hole.diameter_mm)),
            local_mm: local,
            assembly_mm: built.assembly_mm(local),
        });
    }
    // The holes of every other body, and of the plate once combined.
    for (reference, diameter) in &built.drilled {
        if out.iter().any(|m| m.reference == *reference) {
            continue;
        }
        let Some(local) = built.anchor_mm(reference) else {
            continue;
        };
        out.push(Mount {
            reference: reference.clone(),
            what: format!("hole Ø{} mm", number(*diameter)),
            local_mm: local,
            assembly_mm: built.assembly_mm(local),
        });
    }
    if let Some(placement) = &history.placement
        && let Some(local) = built.anchor_mm(&placement.datum)
    {
        out.push(Mount {
            reference: placement.datum.clone(),
            what: format!("held {} face", placement.datum.tag),
            local_mm: local,
            assembly_mm: built.assembly_mm(local),
        });
    }
    out
}

/// What a change does to one mount.
#[derive(Clone, Debug, PartialEq)]
pub enum MountChange {
    /// Same reference, same place in both frames.
    Kept(Mount),
    /// Same reference, another place in at least one frame.
    Moved { before: Mount, after: Mount },
    /// A mount the change adds.
    Added(Mount),
    /// A mount the change would lose: the feature it hangs on fails or no longer publishes it.
    Lost { before: Mount, why: String },
}

impl fmt::Display for MountChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MountChange::Kept(m) => write!(
                f,
                "{} {} stays · assembly {} mm",
                m.what,
                m.reference,
                point(m.assembly_mm)
            ),
            MountChange::Moved { before, after } => write!(
                f,
                "{} {} moves · local {} → {} mm · assembly {} → {} mm",
                after.what,
                after.reference,
                point(before.local_mm),
                point(after.local_mm),
                point(before.assembly_mm),
                point(after.assembly_mm)
            ),
            MountChange::Added(m) => write!(f, "adds {m}"),
            MountChange::Lost { before, why } => {
                write!(f, "{} {} would be lost · {why}", before.what, before.reference)
            }
        }
    }
}

/// What accepting a change would do, computed before it is accepted.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// The change previewed.
    pub change: Change,
    /// The history the change would leave: what accepting saves.
    pub candidate: History,
    /// The accepted part as it stands, evaluated; `None` when it does not evaluate itself.
    pub before: Option<Built>,
    /// The candidate evaluated, or every failed constraint with its dependents.
    pub after: Result<Built, Vec<Failure>>,
    /// What the change does to each mount.
    pub mounts: Vec<MountChange>,
    /// The repair choices still to be made, one of them for each dependent of a removed
    /// reference; empty for any other change.
    pub repairs: Vec<RepairChoice>,
    /// For a drawing edit whose constraints conflict, the constraints (0-based) one of which to
    /// suppress; empty otherwise.
    pub sketch_repairs: Vec<usize>,
}

impl Preview {
    /// Whether the change may be accepted: every feature of the candidate evaluates.
    pub fn acceptable(&self) -> bool {
        self.after.is_ok()
    }

    /// The failed constraints, empty when the change is acceptable.
    pub fn failures(&self) -> &[Failure] {
        match &self.after {
            Ok(_) => &[],
            Err(failures) => failures,
        }
    }

    /// The mounts that depend on a failing feature or that the change would remove.
    pub fn lost(&self) -> Vec<&MountChange> {
        self.mounts
            .iter()
            .filter(|m| matches!(m, MountChange::Lost { .. }))
            .collect()
    }

    /// The body's volume after the change, mm³, when the candidate is the plain plate, whose
    /// closed form is known here. Any other part's volume is the kernel's to evaluate.
    pub fn volume_after_mm3(&self) -> Option<f64> {
        self.after
            .as_ref()
            .ok()
            .filter(|b| b.has_body() && b.solid.volume_mm3 > 0.)
            .map(|b| b.solid.volume_mm3)
    }
}

impl fmt::Display for Preview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let volume = |b: Option<&Built>| match b.filter(|b| b.has_body()) {
            Some(b) if b.solid.volume_mm3 > 0. => format!("{} mm³", number(b.solid.volume_mm3)),
            Some(b) => format!(
                "{} body(ies) for the kernel ({} steps)",
                b.bodies.len(),
                b.program.steps.len()
            ),
            None => "no body".to_owned(),
        };
        let mounts = if self.mounts.is_empty() {
            "no mounts".to_owned()
        } else {
            self.mounts
                .iter()
                .map(|m| m.to_string())
                .collect::<Vec<_>>()
                .join(" | ")
        };
        match &self.after {
            Ok(after) => write!(
                f,
                "Acceptable · {} · volume {} → {} · dependent mounts: {mounts}",
                self.change,
                volume(self.before.as_ref()),
                volume(Some(after))
            ),
            Err(failures) => {
                write!(
                    f,
                    "Not acceptable · {} · failed constraints: {} · dependent mounts: {mounts}",
                    self.change,
                    describe_failures(failures)
                )?;
                if !self.repairs.is_empty() {
                    write!(
                        f,
                        " · choose a repair: {}",
                        self.repairs
                            .iter()
                            .map(repair_text)
                            .collect::<Vec<_>>()
                            .join(" | ")
                    )?;
                }
                if !self.sketch_repairs.is_empty() {
                    write!(
                        f,
                        " · choose a repair: {}",
                        self.sketch_repairs
                            .iter()
                            .map(|k| format!("suppress k{}", k + 1))
                            .collect::<Vec<_>>()
                            .join(" | ")
                    )?;
                }
                f.write_str(" · the accepted part is unchanged")
            }
        }
    }
}

/// Applies `change` to a copy of `accepted`, evaluates it and compares its mounts with the
/// accepted part's. Nothing is accepted here.
pub fn preview(accepted: &History, change: &Change) -> Result<Preview, Error> {
    preview_by(accepted, change, &mut evaluate)
}

/// [`preview`], evaluating both parts through `rebuilds`, so the features a change leaves alone
/// come from its checkpoints.
pub fn preview_with(
    accepted: &History,
    change: &Change,
    rebuilds: &mut Rebuilds,
) -> Result<Preview, Error> {
    preview_by(accepted, change, &mut |h: &History| rebuilds.evaluate(h))
}

fn preview_by(
    accepted: &History,
    change: &Change,
    evaluate: &mut dyn FnMut(&History) -> Result<Built, Vec<Failure>>,
) -> Result<Preview, Error> {
    let candidate = propose(accepted, change)?;
    let repairs = repairs_needed(accepted, change);
    let before = evaluate(accepted).ok();
    let after = evaluate(&candidate);
    let was = before
        .as_ref()
        .map(|b| mounts(accepted, b))
        .unwrap_or_default();
    let mut changes = Vec::new();
    match &after {
        Ok(built) => {
            let now = mounts(&candidate, built);
            for old in &was {
                match now.iter().find(|m| m.same_mount(old)) {
                    None => changes.push(MountChange::Lost {
                        before: old.clone(),
                        why: format!("the change no longer publishes {}", old.reference),
                    }),
                    Some(new)
                        if same(new.local_mm, old.local_mm)
                            && same(new.assembly_mm, old.assembly_mm) =>
                    {
                        changes.push(MountChange::Kept(new.clone()))
                    }
                    Some(new) => changes.push(MountChange::Moved {
                        before: old.clone(),
                        after: new.clone(),
                    }),
                }
            }
            for new in &now {
                if !was.iter().any(|m| m.same_mount(new)) {
                    changes.push(MountChange::Added(new.clone()));
                }
            }
        }
        Err(failures) => {
            for old in &was {
                // A mount hangs on the feature that published its reference. It is lost when that
                // feature fails or depends on one that does; any other mount keeps its place.
                let cause = failures.iter().find(|failure| {
                    failure.feature == old.reference.feature
                        || failure.dependents.contains(&old.reference.feature)
                });
                match cause {
                    Some(failure) => changes.push(MountChange::Lost {
                        before: old.clone(),
                        why: format!("{} fails: {}", failure.feature, failure.reason),
                    }),
                    None => changes.push(MountChange::Kept(old.clone())),
                }
            }
        }
    }
    let sketch_repairs = if after.is_err() {
        sketch_repairs(&candidate, change)
    } else {
        Vec::new()
    };
    Ok(Preview {
        change: change.clone(),
        candidate,
        before,
        after,
        mounts: changes,
        repairs,
        sketch_repairs,
    })
}

impl Mount {
    /// Whether `other` is this mount before or after a change: the same reference, and both holes
    /// or both the held face, so a held face and a hole never stand for each other.
    fn same_mount(&self, other: &Mount) -> bool {
        self.reference == other.reference
            && self.what.starts_with("held") == other.what.starts_with("held")
    }
}

/// The kinds [`Change::Feature`] adds: every solid feature beyond the plate's own controls.
pub const SOLID_KINDS: [FeatureKind; 16] = [
    FeatureKind::DatumPlane,
    FeatureKind::DatumAxis,
    FeatureKind::Extrude,
    FeatureKind::Revolve,
    FeatureKind::Union,
    FeatureKind::Subtract,
    FeatureKind::Intersect,
    FeatureKind::Hole,
    FeatureKind::Fillet,
    FeatureKind::Chamfer,
    FeatureKind::Shell,
    FeatureKind::Pattern,
    FeatureKind::Mirror,
    FeatureKind::Section,
    FeatureKind::Sheet,
    FeatureKind::Flange,
];

/// Refuses a malformed name, or one that already names another feature.
fn check_name(history: &History, feature: Option<FeatureId>, name: &str) -> Result<(), Error> {
    if !valid_name(name) {
        return Err(Error::Refused {
            reason: format!(
                "a name is 1 to 32 lower-case letters, digits and dashes starting with a letter, \
                 not {name:?}"
            ),
        });
    }
    if let Some(other) = history.named(name)
        && Some(other) != feature
    {
        return Err(Error::Refused {
            reason: format!("{name} already names {other}"),
        });
    }
    Ok(())
}

/// The words of a solid command, read left to right.
struct Words<'a> {
    items: Vec<&'a str>,
    at: usize,
    command: &'a str,
}

impl<'a> Words<'a> {
    fn refuse(&self, why: &str) -> Error {
        Error::Refused {
            reason: format!("{:?}: {why}. {}", self.command.trim(), SOLID_HELP),
        }
    }

    fn next(&mut self, what: &str) -> Result<&'a str, Error> {
        let word = self
            .items
            .get(self.at)
            .copied()
            .ok_or_else(|| self.refuse(&format!("{what} is missing")))?;
        self.at += 1;
        Ok(word)
    }

    /// A value in `unit`: `20`, `20mm`, `20 mm` or the name of a dimension.
    fn value(&mut self, what: &str, unit: &str) -> Result<Parameter, Error> {
        let word = self.next(what)?;
        if self.items.get(self.at) == Some(&unit) {
            self.at += 1;
        }
        Parameter::typed(word, unit)
    }

    /// `x,y` or `x,y,z` in millimetres.
    fn coordinates(&mut self, what: &str, count: usize) -> Result<Vec<Parameter>, Error> {
        let word = self.next(what)?;
        let word = word.strip_suffix("mm").unwrap_or(word);
        let parts: Vec<&str> = word.split(',').map(str::trim).collect();
        if parts.len() != count {
            let shape = if count == 3 { "x,y,z" } else { "x,y" };
            return Err(self.refuse(&format!("{what} takes {count} coordinates {shape}")));
        }
        parts.iter().map(|p| Parameter::typed(p, "mm")).collect()
    }

    /// A feature by its number or its name.
    fn feature(&mut self, history: &History, what: &str) -> Result<FeatureId, Error> {
        let word = self.next(what)?;
        feature_named(history, word)
    }

    /// A reference as the part shows it, its feature by number or by name: `7/face:top`,
    /// `boss/edge:p3`.
    fn reference(&mut self, history: &History, what: &str) -> Result<Reference, Error> {
        let word = self.next(what)?;
        let (feature, rest) = word
            .split_once('/')
            .ok_or_else(|| self.refuse(&format!("{what} is a reference such as 7/face:top")))?;
        let id = feature_named(history, feature)?;
        parse_reference(&format!("{}/{rest}", id.0))
    }

    /// The optional words after the fixed ones: each of `keys` at most once, with its value.
    fn options(&mut self, keys: &[&str]) -> Result<Vec<(&'a str, &'a str)>, Error> {
        let mut out: Vec<(&'a str, &'a str)> = Vec::new();
        while self.at < self.items.len() {
            let key = self.items[self.at];
            if !keys.contains(&key) || out.iter().any(|(k, _)| *k == key) {
                return Err(self.refuse(&format!(
                    "{key:?} is not expected here; this command takes {}",
                    keys.join(", ")
                )));
            }
            self.at += 1;
            let value = self.next(key)?;
            // A unit typed apart from its number belongs to it.
            let value = match self.items.get(self.at) {
                Some(&unit) if ["mm", "deg"].contains(&unit) => {
                    self.at += 1;
                    value
                }
                _ => value,
            };
            out.push((key, value));
        }
        Ok(out)
    }

    fn done(&self) -> Result<(), Error> {
        match self.items.get(self.at) {
            None => Ok(()),
            Some(extra) => Err(self.refuse(&format!("{extra:?} is not expected here"))),
        }
    }
}

/// How `Solid command` reads, for a refusal to show.
pub const SOLID_HELP: &str = "Type one of: datum plane NAME [at x,y,z] [tilt DEG] [turn DEG] · \
     datum axis NAME [at x,y,z] [tilt DEG] [turn DEG] · extrude DRAWING HEIGHT [scale S] [as NAME] \
     · revolve DRAWING about AXIS|eN [DEG] [as NAME] · union|subtract|intersect BODY TOOL \
     [as NAME] · drill FACE DIAMETER at x,y [depth MM] · round EDGE RADIUS · chamfer EDGE \
     DISTANCE · shell FACE WALL · pattern HOLE COUNT SPACING [dir DEG] · mirror HOLE [PLANE_X] · \
     section PLANE [OFFSET] [as NAME] · sheet PLANE thickness MM width MM length MM k K \
     [as NAME] · flange SHEET length MM radius MM angle DEG · name FEATURE NAME";

/// A feature by its number (`7`, `feature 7` is typed `7`) or by the name a builder gave it.
pub fn feature_named(history: &History, word: &str) -> Result<FeatureId, Error> {
    let word = word.trim();
    if let Ok(n) = word.parse::<u32>() {
        let id = FeatureId(n);
        return history.feature(id).map(|_| id).ok_or_else(|| Error::Unknown {
            what: format!("{id}"),
        });
    }
    history.named(word).ok_or_else(|| Error::Unknown {
        what: format!("feature named {word:?}"),
    })
}

/// One solid feature as a builder types it into `Solid command` ([`SOLID_HELP`]): features and
/// bodies by number or by name, references as the part shows them (`7/face:top`, a name in place
/// of the number allowed), lengths in mm and angles in degrees unless a dimension's name drives
/// them. Nothing is evaluated here; [`preview`] evaluates the change.
pub fn parse_solid(history: &History, text: &str) -> Result<Change, Error> {
    let mut w = Words {
        items: text.split_whitespace().collect(),
        at: 0,
        command: text,
    };
    let verb = w.next("the command")?;
    let mut parameters = std::collections::BTreeMap::new();
    let mut put = |key: &str, value: Parameter| {
        parameters.insert(key.to_owned(), value);
    };
    let (kind, inputs, name) = match verb {
        "name" => {
            let feature = w.feature(history, "the feature")?;
            let name = w.next("the name")?.to_owned();
            w.done()?;
            return Ok(Change::Name { feature, name });
        }
        "datum" => {
            let kind = match w.next("plane or axis")? {
                "plane" => FeatureKind::DatumPlane,
                "axis" => FeatureKind::DatumAxis,
                other => {
                    return Err(w.refuse(&format!("a datum is a plane or an axis, not {other:?}")));
                }
            };
            let name = w.next("the datum's name")?.to_owned();
            for (key, value) in w.options(&["at", "tilt", "turn"])? {
                match key {
                    "at" => {
                        let mut at = Words {
                            items: vec![value],
                            at: 0,
                            command: text,
                        };
                        let xyz = at.coordinates("at", 3)?;
                        for (k, p) in ["x_mm", "y_mm", "z_mm"].into_iter().zip(xyz) {
                            put(k, p);
                        }
                    }
                    "tilt" => put("tilt_deg", Parameter::typed(value, "deg")?),
                    _ => put("turn_deg", Parameter::typed(value, "deg")?),
                }
            }
            (kind, Vec::new(), Some(name))
        }
        "extrude" => {
            let drawing = w.feature(history, "the drawing")?;
            put("height_mm", w.value("the height", "mm")?);
            let mut name = None;
            for (key, value) in w.options(&["scale", "as"])? {
                match key {
                    "scale" => put("top_scale", Parameter::typed(value, "1")?),
                    _ => name = Some(value.to_owned()),
                }
            }
            (
                FeatureKind::Extrude,
                vec![Reference::new(drawing, "face", "profile")],
                name,
            )
        }
        "revolve" => {
            let drawing = w.feature(history, "the drawing")?;
            if w.next("about")? != "about" {
                return Err(w.refuse("a revolution is typed revolve DRAWING about AXIS"));
            }
            let axis = w.next("the axis")?;
            let axis = if axis.starts_with('e') && axis[1..].parse::<usize>().is_ok() {
                Reference::new(drawing, "edge", axis)
            } else {
                Reference::new(feature_named(history, axis)?, "axis", "base")
            };
            // An angle may follow before the options.
            if let Some(word) = w.items.get(w.at).copied()
                && word != "as"
            {
                put("angle_deg", w.value("the angle", "deg")?);
            }
            let mut name = None;
            for (_, value) in w.options(&["as"])? {
                name = Some(value.to_owned());
            }
            (
                FeatureKind::Revolve,
                vec![Reference::new(drawing, "face", "profile"), axis],
                name,
            )
        }
        "union" | "subtract" | "intersect" => {
            let kind = match verb {
                "union" => FeatureKind::Union,
                "subtract" => FeatureKind::Subtract,
                _ => FeatureKind::Intersect,
            };
            let target = w.feature(history, "the target body")?;
            let tool = w.feature(history, "the tool body")?;
            let mut name = None;
            for (_, value) in w.options(&["as"])? {
                name = Some(value.to_owned());
            }
            (
                kind,
                vec![
                    Reference::new(target, "body", "solid"),
                    Reference::new(tool, "body", "solid"),
                ],
                name,
            )
        }
        "drill" => {
            let face = w.reference(history, "the face")?;
            put("diameter_mm", w.value("the diameter", "mm")?);
            let mut placed = false;
            for (key, value) in w.options(&["at", "depth"])? {
                match key {
                    "at" => {
                        let mut at = Words {
                            items: vec![value],
                            at: 0,
                            command: text,
                        };
                        let xy = at.coordinates("at", 2)?;
                        for (k, p) in ["x_mm", "y_mm"].into_iter().zip(xy) {
                            put(k, p);
                        }
                        placed = true;
                    }
                    _ => put("depth_mm", Parameter::typed(value, "mm")?),
                }
            }
            if !placed {
                return Err(w.refuse("a hole needs its centre: at x,y"));
            }
            (FeatureKind::Hole, vec![face], None)
        }
        "round" | "chamfer" => {
            let edge = w.reference(history, "the edge")?;
            let (kind, key) = match verb {
                "round" => (FeatureKind::Fillet, "radius_mm"),
                _ => (FeatureKind::Chamfer, "distance_mm"),
            };
            put(key, w.value("the size", "mm")?);
            w.done()?;
            (kind, vec![edge], None)
        }
        "shell" => {
            let face = w.reference(history, "the open face")?;
            put("thickness_mm", w.value("the wall", "mm")?);
            w.done()?;
            (FeatureKind::Shell, vec![face], None)
        }
        "pattern" => {
            let hole = w.reference(history, "the hole")?;
            put("count", w.value("the count", "1")?);
            put("spacing_mm", w.value("the spacing", "mm")?);
            for (_, value) in w.options(&["dir"])? {
                put("direction_deg", Parameter::typed(value, "deg")?);
            }
            (FeatureKind::Pattern, vec![hole], None)
        }
        "mirror" => {
            let hole = w.reference(history, "the hole")?;
            if w.items.get(w.at).is_some() {
                put("plane_x_mm", w.value("the plane", "mm")?);
            }
            w.done()?;
            (FeatureKind::Mirror, vec![hole], None)
        }
        "section" => {
            let plane = w.feature(history, "the plane")?;
            if let Some(word) = w.items.get(w.at).copied()
                && word != "as"
            {
                put("offset_mm", w.value("the offset", "mm")?);
            }
            let mut name = None;
            for (_, value) in w.options(&["as"])? {
                name = Some(value.to_owned());
            }
            (
                FeatureKind::Section,
                vec![Reference::new(plane, "plane", "base")],
                name,
            )
        }
        "sheet" => {
            let plane = w.feature(history, "the plane")?;
            let mut name = None;
            for (key, value) in w.options(&["thickness", "width", "length", "k", "as"])? {
                match key {
                    "as" => name = Some(value.to_owned()),
                    "k" => put("k_factor", Parameter::typed(value, "1")?),
                    _ => put(&format!("{key}_mm"), Parameter::typed(value, "mm")?),
                }
            }
            (
                FeatureKind::Sheet,
                vec![Reference::new(plane, "plane", "base")],
                name,
            )
        }
        "flange" => {
            let sheet = w.feature(history, "the sheet")?;
            for (key, value) in w.options(&["length", "radius", "angle"])? {
                match key {
                    "angle" => put("angle_deg", Parameter::typed(value, "deg")?),
                    _ => put(&format!("{key}_mm"), Parameter::typed(value, "mm")?),
                }
            }
            // The strip continues at its free end: the last flange added to it.
            let mut end = sheet;
            for _ in 0..history.features.len() {
                let next = history.features.iter().find(|f| {
                    !f.suppressed
                        && f.kind == FeatureKind::Flange
                        && f.inputs.contains(&Reference::new(end, "edge", "end"))
                });
                match next {
                    Some(f) => end = f.id,
                    None => break,
                }
            }
            (
                FeatureKind::Flange,
                vec![Reference::new(end, "edge", "end")],
                None,
            )
        }
        other => return Err(w.refuse(&format!("{other:?} is not a solid command"))),
    };
    // A sheet's stock and a flange's bend have no defaults: each value is stated.
    if matches!(kind, FeatureKind::Sheet | FeatureKind::Flange) {
        for (key, _) in kind.parameters() {
            if !parameters.contains_key(*key) {
                return Err(w.refuse(&format!("a {} needs {key}", kind.word())));
            }
        }
    }
    Ok(Change::Feature {
        kind,
        inputs,
        parameters,
        name,
    })
}

/// The live feature `id`, when it exists and is not suppressed.
fn live(history: &History, id: FeatureId) -> Option<&super::history::Feature> {
    history.feature(id).filter(|f| !f.suppressed)
}

/// The part's one live feature of `kind`, when it has one.
fn only(history: &History, kind: FeatureKind) -> Option<FeatureId> {
    history
        .features
        .iter()
        .find(|f| f.kind == kind && !f.suppressed)
        .map(|f| f.id)
}

/// The extrusion that is the part's body, or why there is none yet.
fn body_of(history: &History) -> Result<FeatureId, Error> {
    only(history, FeatureKind::Extrude).ok_or_else(|| Error::Refused {
        reason: "the part has no body yet: constrain a sketch and extrude it first".into(),
    })
}

/// Refuses a literal in another unit than the one `kind` reads `name` in. A driven parameter
/// carries the unit it is asked in and is checked against its dimension when evaluated.
fn unit_of(kind: FeatureKind, name: &str, value: &Parameter) -> Result<(), Error> {
    let Some((_, unit)) = kind.parameter(name) else {
        return Err(Error::Unknown {
            what: format!("parameter {name} of a {}", kind.word()),
        });
    };
    if value.unit != unit {
        return Err(Error::Unit {
            text: shown(value),
            expected: unit.to_owned(),
        });
    }
    Ok(())
}

/// A parameter as typed: the dimension's name, or the number with its unit.
fn shown(value: &Parameter) -> String {
    match value.drives() {
        Some(name) => name.to_owned(),
        None => format!("{} {}", value.text, value.unit),
    }
}

fn same(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9)
}

/// A coordinate triple as `(x, y, z)`.
fn point(p: [f64; 3]) -> String {
    format!("({}, {}, {})", number(p[0]), number(p[1]), number(p[2]))
}

/// A length or volume as a builder reads it: at most four decimals, no trailing zeros, never `-0`.
pub fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A feature edit reads a parameter in its own unit, or a named dimension in the one it has.
    #[test]
    fn feature_edits_read_as_the_editor_writes_them() {
        let mut part = new_part("p").unwrap();
        let plane = part.features[0].id;
        part = propose(
            &part,
            &Change::Sketch {
                plane,
                width: Parameter::typed("80", "mm").unwrap(),
                depth: Parameter::typed("40", "mm").unwrap(),
            },
        )
        .unwrap();
        let sketch = part.features[1].id;
        assert_eq!(
            parse_edit(&part, "2/width=100 mm"),
            Ok(Change::Parameter {
                feature: sketch,
                name: "width_mm".into(),
                value: Parameter::typed("100", "mm").unwrap(),
            })
        );
        assert!(matches!(parse_edit(&part, "2/width=10 cm"), Err(Error::Unit { .. })));
        assert!(matches!(parse_edit(&part, "2/radius=1"), Err(Error::Parameter { .. })));
        assert!(matches!(parse_edit(&part, "9/width=1"), Err(Error::Unknown { .. })));
        assert!(parse_edit(&part, "width 100").is_err());
        assert_eq!(
            parse_edit(&part, "span=90"),
            Ok(Change::Dimension {
                name: "span".into(),
                value: Parameter::typed("90", "mm").unwrap(),
            })
        );
    }

    /// A reference is typed exactly as the editor shows it, and a repair is shown as it is typed.
    #[test]
    fn references_and_repairs_read_as_the_editor_writes_them() {
        let edge = Reference::new(FeatureId(3), "edge", "left-front");
        assert_eq!(parse_reference(&edge.to_string()), Ok(edge.clone()));
        assert_eq!(parse_reference(" 3/edge:left-front "), Ok(edge.clone()));
        for bad in ["", "3", "3/edge", "x/edge:left", "3/corner:left", "3/edge:"] {
            assert!(parse_reference(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            repair_text(&RepairChoice::Suppress {
                feature: FeatureId(5)
            }),
            "suppress feature 5"
        );
        assert_eq!(
            repair_text(&RepairChoice::Retarget {
                feature: FeatureId(5),
                from: edge,
                to: Reference::new(FeatureId(3), "edge", "right-front"),
            }),
            "retarget feature 5 to 3/edge:right-front"
        );
    }
}
