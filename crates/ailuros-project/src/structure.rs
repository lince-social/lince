//! What one revision's electronics are made of: its root sheets, its sub-sheets and its boards.
//!
//! Read from the staged bytes alone, the way KiCad itself would find them. A sheet is a sub-sheet
//! when another staged sheet names it as a child; every other sheet is a root. A root sheet must
//! be one its KiCad project lists, by the sheet's own UUID: a root the project does not list, a
//! sheet that does not parse and sheets with no project at all are named as problems rather than
//! counted quietly. A board is any `.kicad_pcb` the revision carries.
//!
//! This is the answer to "is this still a blank project": one root sheet, no sub-sheet and no
//! board, with nothing wrong.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lince_ecad::kicad::project::ProjectFile;
use lince_ecad::kicad::sheet::SheetFile;

use crate::session::Staged;

/// The directory every KiCad source of a project lives under.
const ELECTRONICS: &str = "electronics/";

/// The sheets and boards of one revision, by package path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Structure {
    /// Sheets no other sheet names as its child.
    pub roots: Vec<String>,
    /// Sheets another staged sheet names as its child.
    pub sub_sheets: Vec<String>,
    /// Every `.kicad_pcb`.
    pub boards: Vec<String>,
    /// What keeps the count from being trusted, each with its file.
    pub problems: Vec<String>,
}

impl Structure {
    /// Whether this is exactly one root sheet, no sub-sheet and no board, with nothing wrong.
    pub fn is_blank_sheet(&self) -> bool {
        self.roots.len() == 1
            && self.sub_sheets.is_empty()
            && self.boards.is_empty()
            && self.problems.is_empty()
    }
}

/// The structure of the staged `sources` of one revision.
pub fn of(sources: &BTreeMap<String, Staged>) -> Structure {
    let mut out = Structure::default();
    let mut sheets: BTreeMap<&str, SheetFile> = BTreeMap::new();
    let mut listed: BTreeSet<String> = BTreeSet::new();
    let mut projects = 0usize;
    for (path, staged) in sources {
        let Some(relative) = path.strip_prefix(ELECTRONICS) else {
            continue;
        };
        let name = relative.rsplit('/').next().unwrap_or(relative);
        if path.ends_with(".kicad_sch") {
            match SheetFile::parse(name, &staged.bytes) {
                Ok(sheet) => {
                    sheets.insert(path.as_str(), sheet);
                }
                Err(why) => out
                    .problems
                    .push(format!("{path} does not read as a sheet: {why}")),
            }
        } else if path.ends_with(".kicad_pcb") {
            out.boards.push(path.clone());
        } else if path.ends_with(".kicad_pro") {
            projects += 1;
            match ProjectFile::parse(name, &staged.bytes).and_then(|project| project.sheets()) {
                Ok(refs) => listed.extend(refs.into_iter().map(|sheet| sheet.uuid)),
                Err(why) => out
                    .problems
                    .push(format!("{path} does not list its sheets: {why}")),
            }
        }
    }
    // A child is named relative to its parent's folder; the project's own folder is tried too,
    // so a hierarchy KiCad reads either way is counted the same.
    let mut children: BTreeSet<String> = BTreeSet::new();
    for (path, sheet) in &sheets {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        for child in sheet.sheets() {
            children.insert(join(folder, &child.file));
            children.insert(join(ELECTRONICS, &child.file));
        }
    }
    for (path, sheet) in &sheets {
        if children.contains(*path) {
            out.sub_sheets.push((*path).to_owned());
            continue;
        }
        if projects > 0 && !listed.contains(sheet.uuid()) {
            out.problems.push(format!("{path} is a root sheet its KiCad project does not list"));
        }
        out.roots.push((*path).to_owned());
    }
    if projects == 0 && !sheets.is_empty() {
        out.problems.push("no KiCad project lists these sheets".to_owned());
    }
    out
}

/// `file` named from `folder`. The sheet reader already refuses a `Sheetfile` that is absolute,
/// climbs with `..` or uses a backslash, so only empty and `.` components are left to drop.
fn join(folder: &str, file: &str) -> String {
    folder
        .split('/')
        .chain(file.split('/'))
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

impl fmt::Display for Structure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.roots.len() {
            0 => f.write_str("no root sheet")?,
            1 => f.write_str("1 root sheet")?,
            n => write!(f, "{n} root sheets")?,
        }
        match self.sub_sheets.len() {
            1 => f.write_str(" · 1 sub-sheet")?,
            n => write!(f, " · {n} sub-sheets")?,
        }
        match self.boards.len() {
            0 => f.write_str(" · no board")?,
            1 => f.write_str(" · 1 board")?,
            n => write!(f, " · {n} boards")?,
        }
        for problem in &self.problems {
            write!(f, " · {problem}")?;
        }
        Ok(())
    }
}
