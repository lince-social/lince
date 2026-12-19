//! 01-project.lingua line 37: "Check the physical implementations against that revision
//! independently."
//!
//! A project keeps its sheet, the intended connection, and up to two physical implementations of
//! it: the protoboard (`bench/layout.json` with `bench/contacts.csv`) and any boards
//! (`electronics/*.kicad_pcb`). Each implementation is compared with the same sheet on its own,
//! and answers alone: a resistor moved on the protoboard changes the protoboard's answer and
//! nothing about a board's, and copper cut on a board changes nothing about the protoboard's.
//!
//! The protoboard is compared by terminal label (`R1.2`), as its contact table names them; the
//! sheet's pins are labelled by their symbols' references. A board is compared by persistent pad
//! identity through [`BoardFile::compare_checked`].

use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::sheet::SheetFile;

use super::Session;
use crate::bench::{Contacts, LayoutDoc, groups};
use crate::{Error, RevisionId};

/// Where the protoboard's two sources live.
const LAYOUT: &str = "bench/layout.json";
const CONTACTS: &str = "bench/contacts.csv";

/// One physical implementation, compared with the sheet on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Implementation {
    /// `protoboard` or `board`.
    pub kind: &'static str,
    /// The source it was read from: the contact table, or the board file.
    pub source: String,
    /// The sheet it was compared with, and that sheet's digest.
    pub sheet: String,
    pub sheet_digest: String,
    /// The saved revision the draft is based on, `None` for a draft never saved.
    pub revision: Option<RevisionId>,
    /// Every difference from the sheet, in words that name the terminals involved.
    pub differences: Vec<String>,
}

impl Implementation {
    /// Whether it agrees with the sheet.
    pub fn passed(&self) -> bool {
        self.differences.is_empty()
    }
}

impl Session {
    /// Every physical implementation this draft holds, each compared with the sheet alone.
    ///
    /// Refused when there is no sheet to compare with; an implementation whose files do not read
    /// is refused by name rather than reported as agreeing.
    pub fn implementations(&self) -> Result<Vec<Implementation>, Error> {
        let sheet_path = self
            .first_under("electronics/", ".kicad_sch")
            .ok_or_else(|| Error::Refused("this draft has no sheet to compare with".to_owned()))?;
        let staged = &self.staged[&sheet_path];
        let name = sheet_path.rsplit('/').next().unwrap_or(&sheet_path);
        let sheet = SheetFile::parse(name, &staged.bytes).map_err(|reason| {
            Error::Unsupported {
                what: sheet_path.clone(),
                reason,
            }
        })?;
        let graph = sheet.graph().map_err(|reason| Error::Unsupported {
            what: sheet_path.clone(),
            reason,
        })?;
        let mut out = Vec::new();
        let answer = |kind, source: &str, differences| Implementation {
            kind,
            source: source.to_owned(),
            sheet: sheet_path.clone(),
            sheet_digest: staged.digest.clone(),
            revision: self.base.clone(),
            differences,
        };

        // The protoboard: the sheet's groups by terminal label, against what the contacts join.
        if let (Some(layout), Some(contacts)) = (self.staged.get(LAYOUT), self.staged.get(CONTACTS))
        {
            let layout = LayoutDoc::read(&layout.bytes)?;
            let contacts = Contacts::read(&contacts.bytes)?;
            let reference: BTreeMap<&str, &str> = sheet
                .symbols()
                .iter()
                .map(|symbol| (symbol.uuid.as_str(), symbol.reference.as_str()))
                .collect();
            let drawn: Vec<BTreeSet<String>> = graph
                .groups
                .iter()
                .map(|group| {
                    group
                        .iter()
                        .filter_map(|pin| {
                            reference
                                .get(pin.symbol.as_str())
                                .map(|part| format!("{part}.{}", pin.number))
                        })
                        .collect()
                })
                .collect();
            let wired = groups(&layout, &contacts);
            out.push(answer("protoboard", CONTACTS, partition_differences(&drawn, &wired)));
        }

        // Each board: copper against the sheet by persistent pad identity.
        let boards: Vec<&String> = self
            .staged
            .keys()
            .filter(|path| path.starts_with("electronics/") && path.ends_with(".kicad_pcb"))
            .collect();
        for path in boards {
            let name = path.rsplit('/').next().unwrap_or(path);
            let board =
                BoardFile::parse(name, &self.staged[path].bytes).map_err(|reason| {
                    Error::Unsupported {
                        what: path.clone(),
                        reason,
                    }
                })?;
            let differences = board
                .compare_checked(&graph)
                .map_err(|reason| Error::Unsupported {
                    what: path.clone(),
                    reason,
                })?
                .iter()
                .map(|found| {
                    let pads: Vec<String> = found
                        .pads
                        .iter()
                        .map(|pad| format!("{}:{}", pad.footprint, pad.pad))
                        .collect();
                    format!(
                        "{:?} at pads {} (sheet nets {})",
                        found.kind,
                        pads.join(", "),
                        found.nets.join(", ")
                    )
                })
                .collect();
            out.push(answer("board", path, differences));
        }
        Ok(out)
    }
}

/// How the physical groups differ from the drawn ones, over the terminals both name.
///
/// A drawn terminal no physical group holds is unplaced; one physical group joining terminals of
/// two drawn groups is a short; one drawn group split over physical groups is open.
fn partition_differences(drawn: &[BTreeSet<String>], wired: &[BTreeSet<String>]) -> Vec<String> {
    let mut out = Vec::new();
    let net_of: BTreeMap<&str, usize> = drawn
        .iter()
        .enumerate()
        .flat_map(|(index, group)| group.iter().map(move |t| (t.as_str(), index)))
        .collect();
    let group_of: BTreeMap<&str, usize> = wired
        .iter()
        .enumerate()
        .flat_map(|(index, group)| group.iter().map(move |t| (t.as_str(), index)))
        .collect();
    for group in wired {
        let nets: BTreeSet<usize> = group
            .iter()
            .filter_map(|t| net_of.get(t.as_str()).copied())
            .collect();
        if nets.len() > 1 {
            let terminals: Vec<&str> = group.iter().map(String::as_str).collect();
            out.push(format!(
                "short: {} share one conductor but belong to {} drawn nets",
                terminals.join(", "),
                nets.len()
            ));
        }
    }
    for group in drawn {
        let mut unplaced = Vec::new();
        let mut parts: BTreeSet<usize> = BTreeSet::new();
        for terminal in group {
            match group_of.get(terminal.as_str()) {
                Some(&physical) => {
                    parts.insert(physical);
                }
                None => unplaced.push(terminal.as_str()),
            }
        }
        if parts.len() > 1 {
            let terminals: Vec<&str> = group
                .iter()
                .filter(|t| group_of.contains_key(t.as_str()))
                .map(String::as_str)
                .collect();
            out.push(format!(
                "open: {} are drawn on one net and land on {} separate conductors",
                terminals.join(", "),
                parts.len()
            ));
        }
        if !unplaced.is_empty() {
            out.push(format!("unplaced: {} is drawn and not placed", unplaced.join(", ")));
        }
    }
    out
}
