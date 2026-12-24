use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lince_ecad::kicad::project::ProjectFile;
use lince_ecad::kicad::sheet::SheetFile;

use crate::session::Staged;

const ELECTRONICS: &str = "electronics/";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Structure {
    pub roots: Vec<String>,
    pub sub_sheets: Vec<String>,
    pub boards: Vec<String>,
    pub problems: Vec<String>,
}

impl Structure {
    pub fn is_blank_sheet(&self) -> bool {
        self.roots.len() == 1
            && self.sub_sheets.is_empty()
            && self.boards.is_empty()
            && self.problems.is_empty()
    }
}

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
