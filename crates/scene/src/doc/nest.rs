use std::collections::HashMap;

use super::{DocError, Document, MAX_DEPTH, MAX_EXPANDED, Placement, Pose, Slot};
use crate::ids::{RevisionId, SlotId};

pub type SlotPath = Vec<SlotId>;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Occurrence {
    pub placement: SlotId,
    pub path: SlotPath,
}

impl Occurrence {
    pub fn top(placement: SlotId) -> Occurrence {
        Occurrence {
            placement,
            path: Vec::new(),
        }
    }

    pub fn child(&self, slot: SlotId) -> Occurrence {
        let mut path = self.path.clone();
        path.push(slot);
        Occurrence {
            placement: self.placement,
            path,
        }
    }

    pub fn parent(&self) -> Option<Occurrence> {
        let (_, rest) = self.path.split_last()?;
        Some(Occurrence {
            placement: self.placement,
            path: rest.to_vec(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    pub definition: RevisionId,
    pub own: Pose,
    pub pose: Pose,
    pub overridden: bool,
}

impl Placement {
    pub fn override_of(&self, path: &[SlotId]) -> Option<&Pose> {
        self.overrides
            .binary_search_by(|o| o.path.as_slice().cmp(path))
            .ok()
            .map(|i| &self.overrides[i].pose)
    }

    pub fn hides(&self, path: &[SlotId]) -> bool {
        (1..=path.len()).any(|n| {
            self.hidden
                .binary_search_by(|h| h.as_slice().cmp(&path[..n]))
                .is_ok()
        })
    }
}

pub fn slot_at<'a>(doc: &'a Document, definition: RevisionId, path: &[SlotId]) -> Option<&'a Slot> {
    let mut definition = definition;
    let mut found = None;
    for slot in path.iter().take(MAX_DEPTH + 1) {
        let s = doc.definitions.get(&definition)?.slots.get(slot)?;
        definition = s.definition;
        found = Some(s);
    }
    if path.len() > MAX_DEPTH {
        return None;
    }
    found
}

fn local(
    top: &Placement,
    slots: &std::collections::BTreeMap<SlotId, Slot>,
    prefix: &[SlotId],
    slot: SlotId,
) -> Result<(Pose, Pose, bool), DocError> {
    let mut chain = Vec::new();
    let mut own = None;
    let mut at = Some(slot);
    while let Some(s) = at {
        if chain.len() > MAX_DEPTH {
            return Err(DocError::Invalid("frame parents nest at most 16 levels"));
        }
        let held = slots.get(&s).ok_or(DocError::Missing(s.pid()))?;
        let mut path = prefix.to_vec();
        path.push(s);
        let pose = top.override_of(&path).copied();
        if own.is_none() {
            own = Some((pose.unwrap_or(held.pose), pose.is_some()));
        }
        chain.push(pose.unwrap_or(held.pose));
        at = held.parent;
    }
    let (own, overridden) = own.ok_or(DocError::Missing(slot.pid()))?;
    let mut pose = Pose::IDENTITY;
    for link in chain.iter().rev() {
        pose = pose.compose(link);
    }
    Ok((pose, own, overridden))
}

impl Document {
    pub fn frame(&self, slot: SlotId) -> Result<Pose, DocError> {
        let mut chain = Vec::new();
        let mut at = Some(slot);
        while let Some(s) = at {
            if chain.len() > MAX_DEPTH {
                return Err(DocError::Invalid("frame parents nest at most 16 levels"));
            }
            let p = self.placements.get(&s).ok_or(DocError::Missing(s.pid()))?;
            let link = super::frame_link(p);
            let unit = link.map_or(1.0, |parent| self.unit_metres(parent));
            chain.push(match &p.mount {
                Some(m) if m.attached => m.local().in_metres_of(unit),
                Some(m) => m.last,
                None => p.pose.in_metres_of(unit),
            });
            at = link;
        }
        let mut pose = Pose::IDENTITY;
        for link in chain.iter().rev() {
            pose = pose.compose(link);
        }
        Ok(pose)
    }

    pub fn hidden(&self, occurrence: &Occurrence) -> bool {
        self.placements
            .get(&occurrence.placement)
            .is_some_and(|p| p.hides(&occurrence.path))
    }

    pub fn resolve(&self, occurrence: &Occurrence) -> Result<Resolved, DocError> {
        if occurrence.path.len() > MAX_DEPTH {
            return Err(DocError::Invalid("an assembly nests at most 16 levels"));
        }
        let top = self
            .placements
            .get(&occurrence.placement)
            .ok_or(DocError::Missing(occurrence.placement.pid()))?;
        let mut resolved = Resolved {
            definition: top.definition,
            own: top.pose,
            pose: self.frame(occurrence.placement)?,
            overridden: false,
        };
        for (i, slot) in occurrence.path.iter().enumerate() {
            let definition = self
                .definitions
                .get(&resolved.definition)
                .ok_or(DocError::Missing(resolved.definition.pid()))?;
            let held = definition
                .slots
                .get(slot)
                .ok_or(DocError::Missing(slot.pid()))?;
            let (pose, own, overridden) =
                local(top, &definition.slots, &occurrence.path[..i], *slot)?;
            resolved = Resolved {
                definition: held.definition,
                own,
                pose: resolved.pose.compose(&pose),
                overridden,
            };
        }
        Ok(resolved)
    }

    pub fn occurrences(&self, placement: SlotId) -> Result<Vec<Occurrence>, DocError> {
        fn walk(
            doc: &Document,
            definition: RevisionId,
            at: &Occurrence,
            out: &mut Vec<Occurrence>,
        ) -> Result<(), DocError> {
            if at.path.len() >= MAX_DEPTH {
                return Ok(());
            }
            let held = doc
                .definitions
                .get(&definition)
                .ok_or(DocError::Missing(definition.pid()))?;
            for (slot, s) in &held.slots {
                if out.len() > MAX_EXPANDED {
                    return Err(DocError::Invalid(
                        "an assembly expands to at most 65,536 occurrences",
                    ));
                }
                let child = at.child(*slot);
                out.push(child.clone());
                walk(doc, s.definition, &child, out)?;
            }
            Ok(())
        }
        let top = self
            .placements
            .get(&placement)
            .ok_or(DocError::Missing(placement.pid()))?;
        let root = Occurrence::top(placement);
        let mut out = vec![root.clone()];
        walk(self, top.definition, &root, &mut out)?;
        Ok(out)
    }
}

pub const NO_ROW: u32 = u32::MAX;
pub const MAX_ROWS: usize = 1 << 24;

#[derive(Clone, Debug, Default)]
pub struct Occurrences {
    rows: Vec<(u32, SlotId)>,
    index: HashMap<(u32, SlotId), u32>,
}

impl Occurrences {
    pub fn new() -> Occurrences {
        Occurrences::default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn depth(&self, mut row: u32) -> usize {
        let mut depth = 0;
        while let Some(&(parent, _)) = self.rows.get(row as usize) {
            if parent == NO_ROW {
                break;
            }
            depth += 1;
            row = parent;
        }
        depth
    }

    pub fn child(&mut self, parent: u32, slot: SlotId) -> Result<u32, DocError> {
        if let Some(row) = self.index.get(&(parent, slot)) {
            return Ok(*row);
        }
        if parent != NO_ROW {
            if parent as usize >= self.rows.len() {
                return Err(DocError::Invalid("no such occurrence row"));
            }
            if self.depth(parent) + 1 > MAX_DEPTH {
                return Err(DocError::Invalid("an assembly nests at most 16 levels"));
            }
        }
        if self.rows.len() >= MAX_ROWS {
            return Err(DocError::Invalid("too many occurrence rows"));
        }
        let row = self.rows.len() as u32;
        self.rows.push((parent, slot));
        self.index.insert((parent, slot), row);
        Ok(row)
    }

    pub fn row(&mut self, occurrence: &Occurrence) -> Result<u32, DocError> {
        let mut row = self.child(NO_ROW, occurrence.placement)?;
        for slot in &occurrence.path {
            row = self.child(row, *slot)?;
        }
        Ok(row)
    }

    pub fn find(&self, occurrence: &Occurrence) -> Option<u32> {
        let mut row = *self.index.get(&(NO_ROW, occurrence.placement))?;
        for slot in &occurrence.path {
            row = *self.index.get(&(row, *slot))?;
        }
        Some(row)
    }

    pub fn occurrence(&self, row: u32) -> Option<Occurrence> {
        let mut path = Vec::new();
        let mut at = row;
        loop {
            let &(parent, slot) = self.rows.get(at as usize)?;
            if parent == NO_ROW {
                path.reverse();
                return Some(Occurrence {
                    placement: slot,
                    path,
                });
            }
            path.push(slot);
            at = parent;
        }
    }
}
