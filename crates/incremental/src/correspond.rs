//! Element correspondence and named selections that follow it (INC.T03, M4.R3, D04.3, R0147,
//! R0148, R0149).
//!
//! Every geometry operator returns, with its result, the map from its input's stable element ids
//! to its output's. The seven change kinds of R0148 follow from the map's shape alone, with no
//! nearest-element guess:
//!
//! | Shape of the map for an old element | Change |
//! | --- | --- |
//! | declared ambiguous by the operator | `ambiguous` |
//! | no image | `removed` |
//! | several images | `split` |
//! | one image that other old elements share | `merged` |
//! | one image, the operator changed it | `modified` |
//! | one image, nothing else | `unchanged` |
//! | a new element no old one maps to | `generated` |
//!
//! A [`NamedSelection`] is a bitmap of stable ids carried through a map. A split member follows
//! the policy its selector declared; a member with no image in the map (absent), an ambiguous
//! image, or no successor at all marks the selection for repair and keeps its last resolved
//! members (R0149).

use std::collections::BTreeMap;

use crate::bitmap::Bitmap;

/// What happened to an element, as R0148 names it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Change {
    Unchanged,
    Generated,
    Modified,
    Split,
    Merged,
    Removed,
    Ambiguous,
}

/// Where one old element went.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Image {
    /// Its successors, in the order the operator made them.
    pub targets: Vec<u32>,
    /// The operator changed the element's geometry or data.
    pub modified: bool,
    /// The operator could not say which of `targets` succeeds it.
    pub ambiguous: bool,
}

/// The map from an operator's input elements to its output elements.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ElementMap {
    images: BTreeMap<u32, Image>,
    /// For each new element, how many old elements map to it.
    preimages: BTreeMap<u32, u32>,
    /// New elements no old element maps to.
    generated: Vec<u32>,
}

impl ElementMap {
    pub fn new() -> ElementMap {
        ElementMap::default()
    }

    /// Every id maps to itself, unchanged: a harmless reordering.
    pub fn identity(ids: impl IntoIterator<Item = u32>) -> ElementMap {
        let mut map = ElementMap::new();
        for id in ids {
            map.keep(id);
        }
        map
    }

    fn put(&mut self, old: u32, image: Image) {
        for target in &image.targets {
            *self.preimages.entry(*target).or_default() += 1;
        }
        self.images.insert(old, image);
    }

    /// `old` survives as itself.
    pub fn keep(&mut self, old: u32) {
        self.put(
            old,
            Image {
                targets: vec![old],
                ..Image::default()
            },
        );
    }

    /// `old` survives as `new`, changed.
    pub fn modify(&mut self, old: u32, new: u32) {
        self.put(
            old,
            Image {
                targets: vec![new],
                modified: true,
                ambiguous: false,
            },
        );
    }

    /// `old` became the pieces `new`.
    pub fn split(&mut self, old: u32, new: &[u32]) {
        self.put(
            old,
            Image {
                targets: new.to_vec(),
                modified: true,
                ambiguous: false,
            },
        );
    }

    /// The elements `old` became the one element `new`.
    pub fn merge(&mut self, old: &[u32], new: u32) {
        for &id in old {
            self.put(
                id,
                Image {
                    targets: vec![new],
                    modified: true,
                    ambiguous: false,
                },
            );
        }
    }

    /// `old` is gone.
    pub fn remove(&mut self, old: u32) {
        self.put(old, Image::default());
    }

    /// `new` has no predecessor.
    pub fn generate(&mut self, new: u32) {
        self.generated.push(new);
    }

    /// One of `candidates` succeeds `old`, and the operator cannot say which.
    pub fn ambiguous(&mut self, old: u32, candidates: &[u32]) {
        self.put(
            old,
            Image {
                targets: candidates.to_vec(),
                modified: true,
                ambiguous: true,
            },
        );
    }

    pub fn image(&self, old: u32) -> Option<&Image> {
        self.images.get(&old)
    }

    pub fn generated(&self) -> &[u32] {
        &self.generated
    }

    /// What happened to `old`; `None` when the map does not mention it (absent).
    pub fn change(&self, old: u32) -> Option<Change> {
        let image = self.images.get(&old)?;
        Some(if image.ambiguous {
            Change::Ambiguous
        } else {
            match image.targets.as_slice() {
                [] => Change::Removed,
                [target] if self.preimages.get(target).copied().unwrap_or(0) > 1 => Change::Merged,
                [_] if image.modified => Change::Modified,
                [_] => Change::Unchanged,
                _ => Change::Split,
            }
        })
    }

    /// The map of applying `self`, then `next`: each old element's image is followed through
    /// `next`. An element `next` does not mention becomes absent in the result.
    pub fn then(&self, next: &ElementMap) -> ElementMap {
        let mut out = ElementMap::new();
        for (&old, image) in &self.images {
            let mut targets = Vec::new();
            let mut modified = image.modified;
            let mut ambiguous = image.ambiguous;
            let mut absent = false;
            for &mid in &image.targets {
                match next.images.get(&mid) {
                    Some(step) => {
                        targets.extend(step.targets.iter().copied());
                        modified |= step.modified;
                        ambiguous |= step.ambiguous;
                    }
                    None => absent = true,
                }
            }
            if !absent {
                out.put(
                    old,
                    Image {
                        targets,
                        modified,
                        ambiguous,
                    },
                );
            }
        }
        for &new in next.generated() {
            out.generate(new);
        }
        out
    }
}

/// What a selector declares for a member that is split.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OnSplit {
    /// Every piece is a member.
    Follow,
    /// The selection needs repair.
    Repair,
}

/// Why a selection needs repair.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Problem {
    pub element: u32,
    /// `None`: the map does not mention the element.
    pub change: Option<Change>,
}

/// One carried member, for a report.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Carried {
    pub element: u32,
    pub change: Option<Change>,
    /// For a split member, the policy its selector declared.
    pub policy: Option<OnSplit>,
    /// Its members in the new elements (empty when it blocked).
    pub now: Vec<u32>,
}

/// Whether a selection resolved.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum State {
    Resolved,
    /// Its members are the last resolved ones.
    NeedsRepair(Vec<Problem>),
}

/// A named selection over stable element ids.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NamedSelection {
    pub name: String,
    members: Bitmap,
    on_split: OnSplit,
    state: State,
}

impl NamedSelection {
    pub fn new(name: impl Into<String>, members: Bitmap, on_split: OnSplit) -> NamedSelection {
        NamedSelection {
            name: name.into(),
            members,
            on_split,
            state: State::Resolved,
        }
    }

    /// The members: the last resolved ones while the selection needs repair.
    pub fn members(&self) -> &Bitmap {
        &self.members
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn on_split(&self) -> OnSplit {
        self.on_split
    }

    /// Carries the members through an operator's map. Every member reports what happened to it;
    /// when any blocks, the members stay as they were and the selection needs repair.
    pub fn carry(&mut self, map: &ElementMap) -> Vec<Carried> {
        let mut next = Bitmap::new();
        let mut problems = Vec::new();
        let mut report = Vec::new();
        for element in self.members.iter() {
            let change = map.change(element);
            let targets = map
                .image(element)
                .map(|image| image.targets.clone())
                .unwrap_or_default();
            let (now, policy) = match change {
                Some(Change::Unchanged | Change::Modified | Change::Merged) => (targets, None),
                Some(Change::Split) => match self.on_split {
                    OnSplit::Follow => (targets, Some(OnSplit::Follow)),
                    OnSplit::Repair => (Vec::new(), Some(OnSplit::Repair)),
                },
                Some(Change::Removed | Change::Ambiguous | Change::Generated) | None => {
                    (Vec::new(), None)
                }
            };
            if now.is_empty() {
                problems.push(Problem { element, change });
            }
            next.extend(now.iter().copied());
            report.push(Carried {
                element,
                change,
                policy,
                now,
            });
        }
        if problems.is_empty() {
            self.members = next;
            self.state = State::Resolved;
        } else {
            self.state = State::NeedsRepair(problems);
        }
        report
    }
}

#[cfg(test)]
mod tests;
