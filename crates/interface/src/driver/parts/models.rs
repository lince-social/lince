//! The model each part of the session's sheet links, as a study reads it (Commodity, "Replacing
//! a part with an unsupported model must leave a visible gap in the affected study"; 09, a
//! component's behavior model saved as `Ailuros Model`).
//!
//! A part is never dropped from a study in silence. [`gaps`] names every placed part whose
//! library side a study cannot use: its symbol is not in the project's own library, or the
//! behavior model it links is absent, does not read, selects another revision or is refused by
//! the model checks. Each gap reads `<ref>: <model> unsupported · <reason>` ([`ModelGap::line`]),
//! the line a study shows beside its result. What the native evaluator itself has no equations
//! for is the study's own finding (`experiment::circuit::Unsupported`), said in the same form.

use std::collections::BTreeMap;
use std::path::Path;

use lince_ailuros_project::session::Session;
use lince_ecad::kicad::circuit::ProjectSheet;
use lince_ecad::kicad::component::MODEL_PROPERTY;
use lince_ecad::kicad::library_table::{LibraryTable, TableKind};
use lince_ecad::kicad::symbol::SymbolLibrary;
use lince_mixed_signal::behavior;

/// Where the KiCad project of a package lives.
const ELECTRONICS: &str = "electronics/";

/// One placed part a study cannot model, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModelGap {
    /// The reference its sheet gives it.
    pub(crate) reference: String,
    /// The model it names: its behavior model link, else its symbol.
    pub(crate) model: String,
    /// Why a study cannot use it.
    pub(crate) reason: String,
}

impl ModelGap {
    /// The gap as a study shows it: `RV1: models/RV_10k.json#2 unsupported · …`.
    pub(crate) fn line(&self) -> String {
        format!("{}: {} unsupported · {}", self.reference, self.model, self.reason)
    }
}

/// Every placed part of the session's sheet whose model a study cannot use. `Err` says why the
/// sheet itself does not read, which a study reports rather than treating as no gap.
pub(crate) fn gaps(session: &Session) -> Result<Vec<ModelGap>, String> {
    let files: BTreeMap<String, Vec<u8>> = session
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            path.strip_prefix(ELECTRONICS)
                .map(|name| (name.to_owned(), staged.bytes.clone()))
        })
        .collect();
    gaps_in(&files, |path| session.bytes_of(path))
}

/// [`gaps`] over the KiCad files (by their name inside the KiCad project) and the package's
/// members (by package path), where a linked behavior model lives.
fn gaps_in<'a>(
    files: &BTreeMap<String, Vec<u8>>,
    member: impl Fn(&str) -> Option<&'a [u8]>,
) -> Result<Vec<ModelGap>, String> {
    let sheet = ProjectSheet::read(files)?;
    let table = files
        .get(TableKind::Symbol.file())
        .map(|bytes| LibraryTable::parse(TableKind::Symbol.file(), bytes))
        .transpose()?;
    let mut libraries: BTreeMap<String, Result<SymbolLibrary, String>> = BTreeMap::new();
    let mut out = Vec::new();
    for part in sheet.parts()? {
        let gap = |model: &str, reason: String| ModelGap {
            reference: part.reference.clone(),
            model: model.to_owned(),
            reason,
        };
        let Some((nickname, name)) = part.symbol.split_once(':') else {
            out.push(gap(&part.symbol, "its symbol names no library".to_owned()));
            continue;
        };
        let library = libraries.entry(nickname.to_owned()).or_insert_with(|| {
            let table = table
                .as_ref()
                .ok_or("the project has no sym-lib-table to find its library in")?;
            let entry = table
                .entry(nickname)
                .ok_or_else(|| format!("sym-lib-table names no library {nickname:?}"))?;
            let path = table.resolve(entry, Path::new(""))?;
            let path = path.to_string_lossy();
            let path = path.trim_start_matches("./");
            let bytes = files
                .get(path)
                .ok_or_else(|| format!("its library {path} is not in this project"))?;
            SymbolLibrary::parse(path, bytes)
        });
        let symbol = match library {
            Ok(library) => library.symbol(name),
            Err(why) => {
                out.push(gap(&part.symbol, why.clone()));
                continue;
            }
        };
        let Some(symbol) = symbol else {
            out.push(gap(
                &part.symbol,
                format!("the project library holds no symbol {name:?}"),
            ));
            continue;
        };
        let Some(link) = symbol
            .property(MODEL_PROPERTY)
            .map(|p| p.value.trim())
            .filter(|v| !v.is_empty())
        else {
            continue;
        };
        if let Err(why) = linked(link, &member) {
            out.push(gap(link, why));
        }
    }
    Ok(out)
}

/// Whether the behavior model `link` (`file#revision`) is in the package, reads, is the selected
/// revision and passes the model checks; `Err` says which of these fails.
fn linked<'a>(link: &str, member: &impl Fn(&str) -> Option<&'a [u8]>) -> Result<(), String> {
    let (file, revision) = link
        .rsplit_once('#')
        .ok_or_else(|| "the model link names no revision".to_owned())?;
    let bytes =
        member(file).ok_or_else(|| format!("the linked model {file} is not in this project"))?;
    let definition =
        behavior::parse(bytes).map_err(|e| format!("the linked model {file} does not read: {e}"))?;
    if definition.revision != revision {
        return Err(format!(
            "the link selects revision {revision} of {file}, which holds revision {}",
            definition.revision
        ));
    }
    definition
        .check(&behavior::Limits::default())
        .map_err(|e| format!("the linked model {file} is refused: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ecad::kicad::Identities;
    use lince_ecad::kicad::edit::{self, Change, Edit, Target};
    use lince_ecad::kicad::sexpr::Source;
    use lince_ecad::kicad::sheet;

    /// A two-pin symbol that links `link`, as New component saves a variant's behavior.
    fn definition(link: &str) -> String {
        format!(
            r#"(symbol "RV" (property "Reference" "RV" (at 0 0 0)) (property "Value" "RV" (at 0 0 0))
  (property "{MODEL_PROPERTY}" "{link}" (at 0 0 0) (hide yes))
  (symbol "RV_1_1"
    (pin passive line (at -5.08 0 0) (length 2.54) (name "A") (number "1"))
    (pin passive line (at 5.08 0 180) (length 2.54) (name "B") (number "2"))))"#
        )
    }

    /// A blank project whose library keeps `RV` linking `link`, placed as RV1.
    fn placed(link: &str) -> BTreeMap<String, Vec<u8>> {
        let mut ids = Identities::seeded("model-gaps");
        let mut project: BTreeMap<String, Source> = sheet::blank_files("gaps", &mut ids)
            .unwrap()
            .into_iter()
            .map(|(name, bytes)| {
                let source = Source::parse(&name, &bytes).unwrap();
                (name, source)
            })
            .collect();
        edit::apply(
            &mut project,
            &[Edit {
                file: "Ailuros.kicad_sym".to_owned(),
                target: Target::Root,
                change: Change::CopyLibrarySymbol {
                    definition: definition(link),
                    name: "RV".to_owned(),
                    footprint: "Ailuros:RV".to_owned(),
                },
            }],
        )
        .unwrap();
        edit::apply(
            &mut project,
            &[Edit {
                file: "gaps.kicad_sch".to_owned(),
                target: Target::Root,
                change: Change::AddSymbol {
                    lib_id: "Ailuros:RV".to_owned(),
                    reference: "RV1".to_owned(),
                    value: "10k".to_owned(),
                    at: [50_800_000, 50_800_000],
                    rotation_mdeg: 0,
                    unit: 1,
                    uuid: ids.next(),
                },
            }],
        )
        .unwrap();
        project
            .into_iter()
            .map(|(name, source)| (name, source.bytes().to_vec()))
            .collect()
    }

    #[test]
    fn a_part_whose_model_is_absent_or_unreadable_is_a_named_gap() {
        let files = placed("models/RV.json#1");
        let none = gaps_in(&files, |_| None).unwrap();
        assert_eq!(
            none.iter().map(ModelGap::line).collect::<Vec<_>>(),
            ["RV1: models/RV.json#1 unsupported · the linked model models/RV.json is not in this \
              project"]
        );
        let garbled = gaps_in(&files, |path| (path == "models/RV.json").then_some(&b"nope"[..]))
            .unwrap();
        assert_eq!(garbled.len(), 1);
        assert!(
            garbled[0].line().starts_with(
                "RV1: models/RV.json#1 unsupported · the linked model models/RV.json does not read"
            ),
            "{}",
            garbled[0].line()
        );
        let unrevised = gaps_in(&placed("models/RV.json"), |_| None).unwrap();
        assert_eq!(unrevised[0].reason, "the model link names no revision");
    }

    #[test]
    fn a_part_that_links_no_model_is_left_to_the_native_evaluator() {
        let files = placed("");
        assert!(gaps_in(&files, |_| None).unwrap().is_empty());
    }
}
