//! Component terms cover the linked asset even when its library is local.
//! A board and sheet can contain embedded copies of a restricted asset.
use super::{Session, public_text};
use lince_ecad::{
    catalogue::{
        ArtifactKind as Kind, Permission,
        component::{self, Record},
    },
    kicad::{board::BoardFile, component::footprint_of, sheet::SheetFile, symbol::SymbolLibrary},
};
use std::collections::{BTreeMap, BTreeSet};

fn public_fields(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::String(s) => public_text(s),
        serde_json::Value::Array(a) => a.iter().all(public_fields),
        serde_json::Value::Object(m) => m.iter().all(|(k, v)| public_text(k) && public_fields(v)),
        _ => true,
    }
}

pub(crate) fn component_restrictions(s: &Session) -> BTreeMap<String, &'static str> {
    const PRIVATE: &str = "private component record";
    const RESTRICTED: &str = "component asset lacks redistribution permission";
    let mut hidden = BTreeMap::new();
    let mut symbols = BTreeSet::new();
    let mut footprints = BTreeSet::new();
    let mut restricted = BTreeSet::new();
    let mut approved = BTreeSet::new();
    let mut files = BTreeSet::new();
    for (path, member) in s
        .sources()
        .range(component::PREFIX.to_owned()..)
        .take_while(|(p, _)| p.starts_with(component::PREFIX))
    {
        if path.ends_with(".substitution.json") {
            // The approval repeats both component records and earlier file names.
            if !serde_json::from_slice::<serde_json::Value>(&member.bytes).is_ok_and(|value| {
                ["from", "to", "previous"]
                    .iter()
                    .all(|field| public_fields(&value[*field]))
            }) {
                hidden.insert(path.clone(), PRIVATE);
            }
            continue;
        }
        if !path.ends_with(component::SUFFIX) {
            continue;
        }
        let Ok(record) = Record::read(path, &member.bytes) else {
            hidden.insert(path.clone(), PRIVATE);
            continue;
        };
        if !serde_json::to_value(&record).is_ok_and(|v| public_fields(&v)) {
            hidden.insert(path.clone(), PRIVATE);
        }
        for asset in &record.assets {
            let Some(digest) = &asset.digest else {
                continue;
            };
            if asset.rights.redistribute == Permission::Allowed {
                approved.insert((asset.path.clone(), digest.clone()));
                continue;
            }
            restricted.insert(digest.clone());
            files.insert(asset.path.clone());
            match asset.kind {
                Kind::Symbol => {
                    symbols.insert(record.symbol.clone());
                }
                Kind::Footprint => {
                    if let Some(symbol) = record.asset(Kind::Symbol)
                        && let Some(bytes) = s.bytes_of(&symbol.path)
                        && let Ok(library) = SymbolLibrary::parse(&symbol.path, bytes)
                        && let Some(instance) = library.symbol(&record.symbol)
                    {
                        footprints.insert(footprint_of(instance, &record.symbol));
                    }
                }
                _ => {}
            }
        }
    }
    if files.is_empty() {
        return hidden;
    }
    for (path, member) in s.sources() {
        if restricted.contains(&member.digest)
            || files.contains(path) && !approved.contains(&(path.clone(), member.digest.clone()))
        {
            hidden.insert(path.clone(), RESTRICTED);
            restricted.insert(member.digest.clone());
        }
        if !symbols.is_empty()
            && path.ends_with(".kicad_sch")
            && SheetFile::parse(path, &member.bytes).is_ok_and(|doc| {
                doc.lib_symbols()
                    .iter()
                    .any(|item| symbols.contains(&item.name))
            })
        {
            hidden.insert(path.clone(), "contains an unapproved symbol");
        }
        if !footprints.is_empty()
            && path.ends_with(".kicad_pcb")
            && BoardFile::parse(path, &member.bytes).is_ok_and(|doc| {
                doc.placements()
                    .iter()
                    .any(|p| footprints.contains(&p.lib_id))
            })
        {
            hidden.insert(path.clone(), "contains an unapproved footprint");
        }
    }
    // Identical copies can sort before the library file itself.
    for (path, member) in s.sources() {
        if restricted.contains(&member.digest) {
            hidden.entry(path.clone()).or_insert(RESTRICTED);
        }
    }
    hidden
}
