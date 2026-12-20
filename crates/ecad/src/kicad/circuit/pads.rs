//! Physical pads belong to a particular placed sheet and component. A single
//! KiCad footprint can represent multiple units, each with its own symbol UUID.
use super::{PinId, ProjectSheet, SheetPart};
use crate::kicad::board::{BoardFile, PadRef};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct BoardPins {
    by_pin: BTreeMap<PinId, PadRef>,
    by_pad: BTreeMap<PadRef, PinId>,
}

impl BoardPins {
    pub fn pad(&self, pin: &PinId) -> Option<&PadRef> {
        self.by_pin.get(pin)
    }

    pub fn pin(&self, pad: &PadRef) -> Option<&PinId> {
        self.by_pad.get(pad)
    }
}

impl ProjectSheet {
    /// All the KiCad spellings of one component's footprint path. Different
    /// units of an IC can supply the final UUID.
    pub fn footprint_paths(&self, part: &SheetPart) -> BTreeSet<String> {
        let root = self.files[&self.root].uuid();
        let mut paths = BTreeSet::new();
        for pin in part.pins.values() {
            let path = format!("{}/{}", pin.path.trim_end_matches('/'), pin.symbol);
            if !root.is_empty() {
                paths.insert(format!("/{root}{path}"));
            }
            paths.insert(path);
        }
        paths
    }

    /// Match complete paths in the current hierarchy, independent of annotation.
    /// A part which is absent or has no footprint is left unbound. Two placements
    /// claiming the same component are ambiguous even if they name different units.
    pub fn pins_on(&self, board: &BoardFile) -> Result<BoardPins, String> {
        let mut placements = BTreeMap::<&str, _>::new();
        for p in board.placements() {
            let Some(path) = p
                .path
                .as_deref()
                .filter(|s| s.starts_with('/') && *s != "/")
            else {
                continue;
            };
            if placements.insert(path, p).is_some() {
                return Err(format!("More than one footprint has sheet path {path}"));
            }
        }
        let mut result = BoardPins::default();
        for part in self.parts()? {
            let paths = self.footprint_paths(&part);
            let mut found = paths
                .iter()
                .filter_map(|path| placements.get(path.as_str()));
            let Some(p) = found.next() else { continue };
            if found.next().is_some() {
                return Err(format!(
                    "Separate footprints claim different units of {}",
                    part.reference
                ));
            }
            for (pad, pin) in part.pins {
                if p.footprint.pad(&pad).is_none() {
                    continue;
                }
                let pad = PadRef {
                    footprint: p.uuid.clone(),
                    pad,
                };
                if result.by_pad.insert(pad.clone(), pin.clone()).is_some()
                    || result.by_pin.insert(pin, pad).is_some()
                {
                    return Err(format!("Ambiguous pad assignment on {}", part.reference));
                }
            }
        }
        Ok(result)
    }
}
