//! Ailuros 09, "Open a personal, project or supplier library in Workspace": a library a person
//! grants is copied file by file in the rounds `catalogue::mirror::wanted` asks for, and the
//! catalogue opens the copy. A supplier's KiCad database library (the Lince parts sample) and a
//! personal KiCad symbol library both open, search, inspect and pack a closure that reopens once
//! the granted folder is gone. A folder that lacks the named file or the database it names is
//! refused by name.
#[path = "support/parts.rs"]
mod fixture;

use lince_ecad::catalogue::{
    ArtifactKind, Package, Permission, Quantity, Query, Range, Unit, mirror,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;

/// Copies what `wanted` asks for from `from` (the granted folder) into `to`, as the Workspace
/// fetches it through the grant: a file the folder lacks is asked for once and stays absent.
/// Returns each round's request.
async fn copy(from: &Path, to: &Path, file: &str) -> Vec<Vec<String>> {
    let mut tried = BTreeSet::new();
    let mut rounds = Vec::new();
    loop {
        let wanted = mirror::wanted(to, file, &tried).await.unwrap();
        if wanted.is_empty() {
            return rounds;
        }
        assert!(rounds.len() < 4, "more than four rounds: {rounds:?}");
        for rel in &wanted {
            if let Ok(bytes) = std::fs::read(from.join(rel)) {
                let path = to.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, bytes).unwrap();
            }
            tried.insert(rel.clone());
        }
        rounds.push(wanted);
    }
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[tokio::test]
async fn a_supplier_database_library_opens_from_its_copy_and_its_closure_outlives_the_folder() {
    let granted = tempfile::tempdir().unwrap();
    fixture::build(granted.path()).await.unwrap();
    let local = tempfile::tempdir().unwrap();
    let rounds = copy(granted.path(), local.path(), "parts.kicad_dbl").await;
    assert_eq!(
        rounds,
        vec![
            strings(&["lince-profile.json", "parts.kicad_dbl"]),
            strings(&["parts.sqlite"]),
            strings(&[
                "footprints/Lince_Connector.pretty/PinHeader_1x02.kicad_mod",
                "footprints/Lince_Round.pretty/DIP-8_Round.kicad_mod",
                "footprints/Lince_Round.pretty/LED_0603_Round.kicad_mod",
                "footprints/Lince_Round.pretty/R_0805_Round.kicad_mod",
                "symbols/Lince_Active.kicad_sym",
                "symbols/Lince_Connector.kicad_sym",
                "symbols/Lince_Passive.kicad_sym",
            ]),
            strings(&[
                "3dmodels/Lince_Connector.3dshapes/PinHeader_1x02.wrl",
                "3dmodels/Lince_Round.3dshapes/LED_0603_Round.wrl",
                "3dmodels/Lince_Round.3dshapes/R_0805_Round.wrl",
                "spice/LED_Red.lib",
                "spice/OpAmp_Dual.lib",
            ]),
        ]
    );
    // The granted folder is gone: everything below reads the copy only.
    let source = std::fs::read(granted.path().join("parts.sqlite")).unwrap();
    drop(granted);
    assert_eq!(
        std::fs::read(local.path().join("parts.sqlite")).unwrap(),
        source
    );

    let mut cat = mirror::open(local.path(), "parts.kicad_dbl").await.unwrap();
    assert_eq!(cat.name, "Lince parts");
    assert_eq!(cat.libraries.len(), 4);
    // The profile beside the library gives the fields their units.
    let page = cat
        .search(&Query {
            parameter: Some(Range {
                name: "Resistance".into(),
                min: Some(Quantity::new(9.5e3, Unit::Ohm)),
                max: Some(Quantity::new(10.5e3, Unit::Ohm)),
            }),
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].entry.key, "R-10K-0805");
    let fetched = cat.fetch("Resistors", "R-10K-0805").await.unwrap();
    assert!(fetched.part.is_ok());
    let saved = fetched.package().save().unwrap();
    cat.close().await.unwrap();
    drop(local);

    // Offline: the closure alone holds the part.
    let reopened = Package::reopen(&saved).unwrap();
    assert_eq!(reopened.entry.key, "R-10K-0805");
    assert!(reopened.file(ArtifactKind::Symbol).is_some());
    assert!(reopened.file(ArtifactKind::Footprint).is_some());
    assert_eq!(reopened.part().unwrap().terminals.len(), 2);
}

/// The sample's resistor symbol library as a personal library: the same file under another
/// nickname, its resistor naming the sample's footprint, the LED naming none.
fn personal(dir: &Path) -> Vec<u8> {
    let (_, text) = fixture::FILES
        .iter()
        .find(|(rel, _)| *rel == "symbols/Lince_Passive.kicad_sym")
        .unwrap();
    let anchor = "\t\t(property \"Description\" \"Resistor";
    assert_eq!(text.matches(anchor).count(), 1);
    let text = text.replacen(
        anchor,
        &format!(
            "\t\t(property \"Footprint\" \"Lince_Round:R_0805_Round\" (at 0 0 0) (effects \
             (hide yes)))\n{anchor}"
        ),
        1,
    );
    for (rel, bytes) in [
        ("symbols/Personal.kicad_sym", text.as_str()),
        (
            "footprints/Lince_Round.pretty/R_0805_Round.kicad_mod",
            fixture::FILES
                .iter()
                .find(|(rel, _)| *rel == "footprints/Lince_Round.pretty/R_0805_Round.kicad_mod")
                .unwrap()
                .1,
        ),
    ] {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    text.into_bytes()
}

#[tokio::test]
async fn a_personal_symbol_library_opens_through_an_index_of_its_own() {
    let granted = tempfile::tempdir().unwrap();
    let symbols = personal(granted.path());
    let local = tempfile::tempdir().unwrap();
    let rounds = copy(granted.path(), local.path(), "Personal.kicad_sym").await;
    assert_eq!(
        rounds,
        vec![
            strings(&["lince-profile.json", "symbols/Personal.kicad_sym"]),
            strings(&["footprints/Lince_Round.pretty/R_0805_Round.kicad_mod"]),
            strings(&[
                "3dmodels/Lince_Round.3dshapes/R_0805_Round.wrl",
                "spice/LED_Red.lib",
            ]),
        ]
    );
    drop(granted);

    let mut cat = mirror::open(local.path(), "symbols/Personal.kicad_sym")
        .await
        .unwrap();
    assert_eq!(cat.name, "Personal");
    assert_eq!(cat.libraries.len(), 1);
    assert_eq!(cat.libraries[0].rows, 2);
    let page = cat
        .search(&Query {
            text: Some("resistor".into()),
            ..Query::default()
        })
        .await
        .unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].entry.symbol, "Personal:R");
    assert_eq!(page.hits[0].entry.footprint, "Lince_Round:R_0805_Round");

    let fetched = cat.fetch("Personal", "R").await.unwrap();
    // Its revision is the symbol library's own hash, the same on every copy.
    let digest: String = Sha256::digest(&symbols)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let revision = format!("sha256:{digest}");
    assert_eq!(fetched.entry.revision.as_deref(), Some(revision.as_str()));
    assert!(fetched.part.is_ok(), "{:?}", fetched.part);
    let package = fetched.package();
    for kind in [ArtifactKind::Symbol, ArtifactKind::Footprint] {
        let file = package.file(kind).unwrap();
        assert_eq!(file.redistribute, Permission::NotStated);
    }
    assert_eq!(package.shareable().count(), 0);
    // The LED names no footprint: inspectable, not importable.
    let led = cat.fetch("Personal", "LED").await.unwrap();
    assert!(led.part.is_err());
    cat.close().await.unwrap();

    // Reopening indexes the library afresh: the same rows, the same revision.
    let mut again = mirror::open(local.path(), "Personal.kicad_sym").await.unwrap();
    let fetched = again.fetch("Personal", "R").await.unwrap();
    assert_eq!(fetched.entry.revision.as_deref(), Some(revision.as_str()));
    again.close().await.unwrap();
}

#[tokio::test]
async fn a_folder_without_its_library_or_database_is_refused_by_name() {
    for file in ["../parts.kicad_dbl", "notes.txt", ".kicad_dbl", "a/b.kicad_sym"] {
        assert!(mirror::Named::read(file).is_err(), "{file}");
    }
    let dir = tempfile::tempdir().unwrap();
    let tried = BTreeSet::from(["lince-profile.json".to_owned(), "parts.kicad_dbl".to_owned()]);
    let err = mirror::wanted(dir.path(), "parts.kicad_dbl", &tried)
        .await
        .unwrap_err();
    assert_eq!(err, "the folder holds no parts.kicad_dbl");

    let (_, dbl) = fixture::FILES
        .iter()
        .find(|(rel, _)| *rel == "parts.kicad_dbl")
        .unwrap();
    std::fs::write(dir.path().join("parts.kicad_dbl"), dbl).unwrap();
    let mut tried = tried;
    tried.insert("parts.sqlite".to_owned());
    let err = mirror::wanted(dir.path(), "parts.kicad_dbl", &tried)
        .await
        .unwrap_err();
    assert_eq!(
        err,
        "the folder holds no parts.sqlite, the database parts.kicad_dbl names"
    );
}
