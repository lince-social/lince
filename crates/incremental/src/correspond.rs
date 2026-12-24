use std::collections::BTreeMap;

use crate::bitmap::Bitmap;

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

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Image {
    pub targets: Vec<u32>,
    pub modified: bool,
    pub ambiguous: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ElementMap {
    images: BTreeMap<u32, Image>,
    preimages: BTreeMap<u32, u32>,
    generated: Vec<u32>,
}

impl ElementMap {
    pub fn new() -> ElementMap {
        ElementMap::default()
    }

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

    pub fn keep(&mut self, old: u32) {
        self.put(
            old,
            Image {
                targets: vec![old],
                ..Image::default()
            },
        );
    }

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

    pub fn remove(&mut self, old: u32) {
        self.put(old, Image::default());
    }

    pub fn generate(&mut self, new: u32) {
        self.generated.push(new);
    }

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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OnSplit {
    Follow,
    Repair,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Problem {
    pub element: u32,
    pub change: Option<Change>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Carried {
    pub element: u32,
    pub change: Option<Change>,
    pub policy: Option<OnSplit>,
    pub now: Vec<u32>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum State {
    Resolved,
    NeedsRepair(Vec<Problem>),
}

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

    pub fn members(&self) -> &Bitmap {
        &self.members
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn on_split(&self) -> OnSplit {
        self.on_split
    }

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
