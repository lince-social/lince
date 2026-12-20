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
//! identity through [`BoardFile::compare_project`].

use std::collections::{BTreeMap, BTreeSet};

use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::circuit::ProjectSheet;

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
    /// The root sheet and the digest of the complete hierarchy and project identity.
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
        let files: BTreeMap<String, Vec<u8>> = self.staged.iter()
            .filter_map(|(path, staged)| {
                let name = path.strip_prefix("electronics/")?;
                (name.ends_with(".kicad_sch") || name.ends_with(".kicad_pro"))
                    .then(|| (name.to_owned(), staged.bytes.clone()))
            }).collect();
        let sheet = ProjectSheet::read(&files).map_err(Error::Refused)?;
        let sheet_path = format!("electronics/{}", sheet.root());
        let revisions = files.keys().map(|name| {
            let source = &self.staged[&format!("electronics/{name}")];
            (name.as_str(), source.digest.as_str())
        }).collect::<BTreeMap<_, _>>();
        let sheet_digest = super::sha256_hex(&serde_json::to_vec(&revisions)
            .map_err(|e| Error::Refused(e.to_string()))?);
        let mut out = Vec::new();
        let answer = |kind, source: &str, differences| Implementation {
            kind,
            source: source.to_owned(),
            sheet: sheet_path.clone(),
            sheet_digest: sheet_digest.clone(),
            revision: self.base.clone(),
            differences,
        };

        // The protoboard: the sheet's groups by terminal label, against what the contacts join.
        if let (Some(layout), Some(contacts)) = (self.staged.get(LAYOUT), self.staged.get(CONTACTS))
        {
            let layout = LayoutDoc::read(&layout.bytes)?;
            let contacts = Contacts::read(&contacts.bytes)?;
            let mut drawn: Vec<BTreeSet<String>> = sheet.intended().iter()
                .map(|pins| pins.iter().filter_map(|pin| sheet.label(pin)).collect())
                .collect();
            let wired = groups(&layout, &contacts);
            // An unwired pin has no graph group. When it is present on
            // the bench it must stay isolated there too. Otherwise even
            // a completely unwired schematic would agree with a short.
            let mut named: BTreeSet<_> = drawn.iter().flatten().cloned().collect();
            for lead in wired.iter().flatten() {
                if named.insert(lead.clone()) && sheet.terminal(lead).is_ok() {
                    drawn.push(BTreeSet::from([lead.clone()]));
                }
            }
            let mut differences = sheet.realized(&wired).unknown;
            differences.extend(partition_differences(&drawn, &wired));
            out.push(answer("protoboard", CONTACTS, differences));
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
                .compare_project(&sheet)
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
