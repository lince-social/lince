//! Package.lingua: every supported source family has a reader, a validator and a selection
//! resolver, and a path no family claims stays intact and read-only.
//!
//! The valid samples are the bytes Lince itself writes — the six blank seeds and the published
//! divider card — so the test proves the registry accepts what the editors produce, not what the
//! test author guessed. Each family also gets one broken sample that must be refused by name.

#[path = "../../ecad/tests/support/parts.rs"]
mod fixture;
#[path = "support/campaign.rs"]
mod sample;
#[path = "support/sources.rs"]
mod additional;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::{Archive, Source as _};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Link, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Seed, Session};
use lince_ailuros_project::sources::{Registry, Support};

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
);

/// A supplier solid as it arrives: STEP AP214 text, imported byte for byte (04).
const BRACKET_STEP: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('a supplier bracket'),'2;1');
FILE_NAME('bracket.step','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
ENDSEC;
END-ISO-10303-21;
";

/// An accepted solid's export: STEP AP242 text (04).
/// The measured record of the plate's solid, as `lince_world::cad::exchange::Record` writes it.
const PLATE_RECORD: &str = r#"{
  "schema": "ailuros.solid-record/1",
  "part": "plate",
  "revision": "3",
  "kernel": "brepkit",
  "version": "4.12.9",
  "model_precision_mm": 0.0001,
  "offset_mm": [0.0, 0.0, 0.0],
  "frames": {},
  "bodies": []
}
"#;

const PLATE_AP242: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('the divider plate'),'2;1');
FILE_NAME('plate.step','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
ENDSEC;
END-ISO-10303-21;
";

/// A delivery drawing (19) as `ailuros.drawing/1` writes it: one view holding the canonical
/// dimensioned line of an 80 mm edge with ±0.3 mm, and one note.
const CARRIER_DRAWING: &str = concat!(
    "<svg xmlns=\"http://www.w3.org/2000/svg\" data-schema=\"ailuros.drawing/1\" ",
    "data-sheet=\"carrier\">\n",
    "<g data-view=\"plan\">\n",
    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"92mm\" height=\"12mm\" ",
    "viewBox=\"-46 -26 92 12\"><metadata>carrier.2.width_mm@0123456789ab -40 -20 40 -20 0.3 0.3",
    "</metadata><line id=\"edge\" x1=\"-40\" y1=\"-20\" x2=\"40\" y2=\"-20\" ",
    "stroke=\"black\"/><text x=\"-40\" y=\"-20\" font-size=\"3\">80 mm +0.3 / -0.3</text></svg>\n",
    "</g>\n",
    "<text data-note=\"1\">general tolerances ISO 2768-m unless stated</text>\n",
    "</svg>\n",
);

/// [`CARRIER_DRAWING`] with its drawn length changed by hand.
const CARRIER_DRAWING_EDITED: &str = concat!(
    "<svg xmlns=\"http://www.w3.org/2000/svg\" data-schema=\"ailuros.drawing/1\" ",
    "data-sheet=\"carrier\">\n",
    "<g data-view=\"plan\">\n",
    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"92mm\" height=\"12mm\" ",
    "viewBox=\"-46 -26 92 12\"><metadata>carrier.2.width_mm@0123456789ab -40 -20 40 -20 0.3 0.3",
    "</metadata><line id=\"edge\" x1=\"-40\" y1=\"-20\" x2=\"40\" y2=\"-20\" ",
    "stroke=\"black\"/><text x=\"-40\" y=\"-20\" font-size=\"3\">79 mm +0.3 / -0.3</text></svg>\n",
    "</g>\n",
    "<text data-note=\"1\">general tolerances ISO 2768-m unless stated</text>\n",
    "</svg>\n",
);

/// A 3MF build: an OPC package with its content types, root relationship and one model part in
/// millimetres.
fn plate_3mf() -> Vec<u8> {
    use std::io::Write as _;
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::<u8>::new()));
    for (name, text) in [
        (
            "[Content_Types].xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>\n",
        ),
        (
            "_rels/.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>\n",
        ),
        (
            "3D/3dmodel.model",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\"><resources/><build/></model>\n",
        ),
    ] {
        zip.start_file(name, options).expect("an entry starts");
        zip.write_all(text.as_bytes()).expect("an entry writes");
    }
    zip.finish().expect("the package closes").into_inner()
}

/// One member of the published card.
fn card(path: &str) -> Vec<u8> {
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let mut bytes = Vec::new();
    archive
        .open(path)
        .expect("the member exists")
        .read_to_end(&mut bytes)
        .expect("the member reads");
    bytes
}

#[test]
fn every_supported_family_reads_validates_and_resolves_its_own_files() {
    let registry = Registry::standard();
    let project = ProjectId("Head".to_owned());

    // Valid samples: every file the six blank seeds write, plus the families no seed writes.
    let mut valid: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for seed in [
        Seed::Sheet,
        Seed::Component,
        Seed::Protoboard,
        Seed::Part,
        Seed::Assembly,
        Seed::Experiment,
    ] {
        let (session, _) = Session::new_project("Head", seed).expect("a blank project");
        for (path, staged) in session.sources() {
            valid.insert(path.clone(), staged.bytes.clone());
        }
    }
    valid.insert(
        "electronics/divider.kicad_pcb".to_owned(),
        card("electronics/divider.kicad_pcb"),
    );
    valid.insert(
        "electronics/Ailuros.pretty/R_Test.kicad_mod".to_owned(),
        card("electronics/Ailuros.pretty/R_Test.kicad_mod"),
    );
    valid.insert(
        "assembly/model-selections.json".to_owned(),
        lince_ailuros_project::sources::write_model_selections(&[
            lince_ailuros_project::sources::ModelSelection {
                occurrence: "J1".to_owned(),
                variant: "3-pin".to_owned(),
                interface_revision: "1".to_owned(),
                model: "divider-connector".to_owned(),
                model_revision: "1".to_owned(),
                file: "experiments/j1.json".to_owned(),
                digest: "5f0e0b3a9c4d2e1f00112233445566778899aabbccddeeff0011223344556677".to_owned(),
                ports: BTreeMap::from([("p2".to_owned(), "J1.2".to_owned())]),
                overrides: BTreeMap::new(),
            },
        ])
        .expect("a selection list writes"),
    );
    // The plan's contact table (10-schematics.lingua): one lead and one jumper, so a contact can
    // be selected in it.
    valid.insert(
        "bench/contacts.csv".to_owned(),
        b"part,pin,socket\nJ1,1,A1\nW1,1,C2\nW1,2,C6\n".to_vec(),
    );
    valid.insert(
        "requirements/dependencies.json".to_owned(),
        lince_ailuros_package::Inventory::new(Vec::new())
            .to_json()
            .expect("an empty inventory writes")
            .into_bytes(),
    );
    valid.insert(
        "requirements/decisions.json".to_owned(),
        b"{\n  \"schema\": \"ailuros.decisions/1\",\n  \"decisions\": []\n}\n".to_vec(),
    );
    valid.insert(
        "materials/copper.json".to_owned(),
        b"{\n  \"schema\": \"ailuros.materials/1\",\n  \"properties\": []\n}\n".to_vec(),
    );
    valid.insert(
        "assembly/bindings/J1-sense.json".to_owned(),
        // The plan's version 1 binding record (02-interfaces.lingua), before a board exists.
        b"{\n  \"schema\": \"lince.hardware-bindings/1\",\n  \"occurrence\": \"head-test\",\n  \"port\": \"sense\",\n  \"sheet_path\": \"/9a510d2b-744a-40a6-aaeb-000000000001\",\n  \"symbol_uuid\": \"9a510d2b-744a-40a6-aaeb-000000000002\",\n  \"pin\": \"2\"\n}\n".to_vec(),
    );
    // The design and its connectors, as Lince writes them for a project with no part yet.
    valid.insert(
        "assembly/scene.json".to_owned(),
        lince_ailuros_project::scene::write(&lince_scene::doc::Document::new())
            .expect("a blank scene writes"),
    );
    valid.insert(
        "assembly/connectors.json".to_owned(),
        lince_ailuros_project::connectors::Connectors::default()
            .write()
            .expect("an empty connectors file writes"),
    );

    // A kept supplier part, as the catalogue packs it: its closure, its fork and the 3D and SPICE
    // files the fixture holds for it.
    let kept = kept_led();
    let folder = "electronics/parts/Diodes/LED-RED-0603/";
    valid.insert(
        format!("{folder}closure.json"),
        kept.save().expect("the closure saves"),
    );
    valid.insert(
        format!("{folder}fork.json"),
        lince_ecad::catalogue::Fork::new(kept)
            .expect("the LED pins")
            .save()
            .expect("the fork saves"),
    );
    for (file, held) in [
        ("LED_0603_Round.wrl", "3dmodels/Lince_Round.3dshapes/LED_0603_Round.wrl"),
        ("LED_Red.lib", "spice/LED_Red.lib"),
    ] {
        let (_, text) = fixture::FILES
            .iter()
            .find(|(at, _)| *at == held)
            .expect("the fixture holds the file");
        valid.insert(format!("{folder}{file}"), text.as_bytes().to_vec());
    }

    // The requirement set, as its own writer leaves it with one requirement.
    let mut requirements = lince_ailuros_project::requirements::Requirements::default();
    requirements
        .apply(&lince_ailuros_project::requirements::Change::Add(
            lince_ailuros_project::requirements::Requirement {
                id: "R1".to_owned(),
                statement: "The divider output stays near half the supply".to_owned(),
                quantity: "output voltage".to_owned(),
                unit: "V".to_owned(),
                bound: lince_ailuros_project::requirements::Bound::parse("2.5 ± 0.1")
                    .expect("a bound"),
                conditions: Vec::new(),
                method: lince_ailuros_project::acceptance::Method::Test,
                evidence: Vec::new(),
                traces: Vec::new(),
            },
        ))
        .expect("a requirement is attached");
    valid.insert(
        lince_ailuros_project::requirements::PATH.to_owned(),
        requirements.write().expect("the set writes"),
    );

    // The first bench binding, in the form the binder (`lince_ailuros::bench`) writes it.
    valid.insert(
        lince_ailuros_project::bench_devices::PATH.to_owned(),
        BENCH_DEVICES.as_bytes().to_vec(),
    );

    valid.insert(
        "assembly/routing.json".into(),
        br#"{"schema":"ailuros.routing/1","routes":{},"limits":{},"order":[]}"#.to_vec(),
    );
    valid.insert(
        "materials/layups.json".into(),
        br#"{"schema":"ailuros.layups/1","parts":{}}"#.to_vec(),
    );
    valid.insert(
        lince_ailuros_project::board_measurements::PATH.to_owned(),
        lince_ailuros_project::board_measurements::Measurements::read(None)
            .unwrap()
            .write()
            .unwrap(),
    );
    valid.insert(
        "assembly/service.json".to_owned(),
        br#"{"schema":"ailuros.service/1","placements":{}}"#.to_vec(),
    );

    // The removal steps of an assembly that names none yet, as `removals::Removals::write` writes
    // an empty set.
    valid.insert(
        lince_ailuros_project::removals::PATH.to_owned(),
        b"{\n  \"removals\": [],\n  \"schema\": \"ailuros.removals/1\"\n}\n".to_vec(),
    );

    // A schema 1 original as a conversion keeps it: B43, byte for byte.
    valid.insert(
        "electronics/schema1/b43.json".to_owned(),
        include_bytes!("../../ecad/tests/fixtures/b43.json").to_vec(),
    );

    // The housing opening, exactly as the card publishes it.
    valid.insert(
        lince_ailuros_project::opening::PATH.to_owned(),
        card(lince_ailuros_project::opening::PATH),
    );

    // The firmware records of one folder, as Devices writes them.
    valid.insert(
        "firmware/head/installation.json".to_owned(),
        FIRMWARE_INSTALLATION.as_bytes().to_vec(),
    );
    valid.insert(
        "firmware/head/enrollment.json".to_owned(),
        FIRMWARE_ENROLLMENT.as_bytes().to_vec(),
    );

    // The solid exchange files (04): an import kept as it arrived, an AP242 export and a 3MF build.
    valid.insert(
        "mechanical/imports/bracket.step".to_owned(),
        BRACKET_STEP.as_bytes().to_vec(),
    );
    valid.insert("mechanical/plate.step".to_owned(), PLATE_AP242.as_bytes().to_vec());
    valid.insert("mechanical/plate.3mf".to_owned(), plate_3mf());
    // The measured record of the plate's accepted solid (04): derived, though it ends in `.json`.
    valid.insert(
        "mechanical/plate.solid.json".to_owned(),
        PLATE_RECORD.as_bytes().to_vec(),
    );
    assert_eq!(
        registry.family_of("mechanical/plate.solid.json"),
        Some("mechanical-solid-record"),
        "the longer .solid.json wins over the feature history's .json"
    );
    assert_eq!(
        registry.role_of("mechanical/plate.solid.json"),
        lince_ailuros_package::manifest::Role::Derived
    );
    assert_eq!(
        registry.role_of("mechanical/plate.json"),
        lince_ailuros_package::manifest::Role::Source
    );
    // The bench power record (12), as its own writer leaves an empty one.
    valid.insert(
        lince_ailuros_project::power::record::PATH.to_owned(),
        lince_ailuros_project::power::record::PowerRecord::default()
            .bytes()
            .expect("an empty power record writes"),
    );
    // The system record (15), as its own writer leaves an empty one.
    valid.insert(
        lince_ailuros_project::system::PATH.to_owned(),
        lince_ailuros_project::system::SystemRecord::default()
            .bytes()
            .expect("an empty system record writes"),
    );

    // The cable record (10), an empty one.
    valid.insert(
        lince_ailuros_project::cables::PATH.to_owned(),
        lince_ailuros_project::cables::Cables::new()
            .write()
            .expect("an empty cable record writes"),
    );

    // The accepted manufacturing delivery (19): the IPC-2581 revision C export of the published
    // card, and the record of its acceptance.
    let card_board = lince_ecad::prototype::divider_board().expect("the accepted card");
    valid.insert(
        "release/divider.xml".to_owned(),
        lince_ecad::fabrication::export_ipc2581(
            &card_board,
            card_board.revision(),
            &lince_ecad::routing::Layers::two_sided(),
        )
        .expect("the card exports as IPC-2581 revision C")
        .into_bytes(),
    );
    valid.insert(
        "release/delivery.json".to_owned(),
        b"{\"schema\": \"ailuros.delivery/1\", \"history\": []}\n".to_vec(),
    );
    // A drawing of the delivery: the carrier's 80 mm width in its canonical dimensioned line,
    // worked by hand (the edge from (-40, -20) to (40, -20), its box 6 mm around it), and a note.
    valid.insert("release/carrier.svg".to_owned(), CARRIER_DRAWING.as_bytes().to_vec());
    // A material's evidence (06): a coupon table, its metadata and an offline supplier pack.
    valid.insert(
        "evidence/materials/coupon-c1.csv".to_owned(),
        b"sample_id,length_mm,width_mm,thickness_mm,mass_g\nC1,100.00,20.00,2.00,10.00\n".to_vec(),
    );
    valid.insert(
        "evidence/materials/coupon-c1.json".to_owned(),
        b"{\"source\": \"synthetic\", \"revision\": 1, \"temperature_C\": 20, \
          \"absolute_bounds\": {\"length_mm\": 0.01, \"width_mm\": 0.01, \
          \"thickness_mm\": 0.01, \"mass_g\": 0.02}}"
            .to_vec(),
    );
    valid.insert(
        "evidence/materials/sheet-7.json".to_owned(),
        b"{\"schema\": 1, \"revision\": \"sheet-7\", \"entries\": []}".to_vec(),
    );
    // The rating checks a run of the compiled circuit keeps (Blink): derived, though it ends in
    // `.json` under the recipes' folder.
    valid.insert(
        "experiments/compiled.rating-checks.json".to_owned(),
        b"{\"schema\": \"ailuros.rating-checks/1\", \"checks\": []}\n".to_vec(),
    );
    assert_eq!(
        registry.family_of("experiments/compiled.rating-checks.json"),
        Some("experiment-rating-checks"),
        "the longer .rating-checks.json wins over the recipe's .json"
    );
    assert_eq!(
        registry.role_of("experiments/compiled.rating-checks.json"),
        lince_ailuros_package::manifest::Role::Derived
    );
    assert_eq!(
        registry.role_of("experiments/Head.json"),
        lince_ailuros_package::manifest::Role::Source
    );

    additional::examples(&mut valid);
    valid.insert("release/plate.step".into(), PLATE_AP242.as_bytes().to_vec());
    valid.insert("release/plate.3mf".into(), plate_3mf());
    let mut covered: BTreeSet<&'static str> = BTreeSet::new();
    for (path, bytes) in &valid {
        let handler = registry
            .handler(path)
            .unwrap_or_else(|| panic!("a family claims {path}"));
        let family = handler.family();
        covered.insert(family.id);
        assert!(
            family.operations.contains(&"read"),
            "{path}: {} reads",
            family.id
        );
        handler
            .validate(path, bytes)
            .unwrap_or_else(|why| panic!("{path} validates as {}: {why}", family.id));
        assert_eq!(
            handler.support(bytes),
            Support::Writable,
            "{path}: Lince's own bytes are writable"
        );
        // Each family resolves selections of its own kind: a contact table answers for a hole,
        // a model-selection list for an occurrence port, every other family for the file itself.
        let key = match family.id {
            "bench-contacts" => ObjectKey::Contact {
                hole: "A1".to_owned(),
            },
            "assembly-model-selections" => ObjectKey::Port {
                occurrence: "J1".to_owned(),
                port: "J1.2".to_owned(),
            },
            _ => {
                ObjectRef::source(&project, path)
                    .expect("a complete reference")
                    .key
            }
        };
        let resolved = handler
            .resolve(&project, bytes, &key)
            .unwrap_or_else(|why| panic!("{path} resolves a selection: {why}"));
        assert_eq!(
            resolved.object.key, key,
            "{path}: the selection resolves to itself"
        );
        assert_eq!(resolved.object.project, project);
        match family.id {
            "bench-contacts" => assert!(
                resolved.links.is_empty(),
                "{path}: an occupied hole resolves and invents no link: {:?}",
                resolved.links
            ),
            "assembly-model-selections" => assert!(
                matches!(
                    resolved.links.as_slice(),
                    [Link::To { relation: "model-port", object }]
                        if object.key == ObjectKey::Port {
                            occurrence: "divider-connector".to_owned(),
                            port: "p2".to_owned(),
                        }
                ),
                "{path}: J1.2 leads to the model's port p2: {:?}",
                resolved.links
            ),
            _ => {}
        }
        // A selection the file does not contain is unresolved, not invented.
        let absent = match family.id {
            "bench-contacts" => Some(ObjectKey::Contact {
                hole: "Z9".to_owned(),
            }),
            "assembly-model-selections" => Some(ObjectKey::Port {
                occurrence: "R7".to_owned(),
                port: "R7.1".to_owned(),
            }),
            _ => None,
        };
        if let Some(absent) = absent {
            assert!(
                handler.resolve(&project, bytes, &absent).is_err(),
                "{path}: {absent:?} is not in the file"
            );
        }
    }
    let every: BTreeSet<&'static str> =
        registry.families().iter().map(|family| family.id).collect();
    assert_eq!(covered, every, "every registered family was exercised");

    // The published card's own contact table and binding are in the plan's formats
    // (10-schematics.lingua, 02-interfaces.lingua), so the families that own them can edit them.
    for path in [
        "bench/contacts.csv",
        "assembly/bindings.json",
        "electronics/divider.kicad_sch",
        "electronics/divider.kicad_pcb",
    ] {
        let bytes = card(path);
        registry
            .validate(path, &bytes)
            .unwrap_or_else(|why| panic!("the published {path} validates: {why}"));
        assert_eq!(
            registry.support(path, &bytes),
            Support::Writable,
            "the published {path} is writable"
        );
    }

    // Library tables count versions with small integers: the blank seed's own table is writable
    // (above), and only a table newer than the codec stays read-only.
    match registry.support(
        "electronics/fp-lib-table",
        b"(fp_lib_table\n  (version 99)\n)\n",
    ) {
        Support::ReadOnly { reason } => assert!(reason.contains("99"), "{reason}"),
        other => panic!("a newer table stays read-only, got {other:?}"),
    }

    // Broken samples: each family refuses one, naming the file.
    let build = plate_3mf();
    let broken: &[(&str, &[u8])] = &[
        ("logic/adder.sv", b"\0"),
        ("experiments/fmu/bad.fmu", b"truncated"),
        ("evidence/repeat-divider.comparison.json", b"[]"),
        ("experiments/physical-trials/plate.json", b"{}"),
        ("evidence/physical-trials/reading.json", b"[]"),
        ("experiments/attempts/heat.plate/bad.json", b"{}"),
        ("experiments/producing-tools.json", b"[]"),
        ("experiments/heat.plate.retention.json", b"{}"),
        ("mechanical/plate.json", br#"{"width":1,"height":1,"depth":1,"bore":2,"fillet":0,"shell":0,"top_scale":1}"#),
        ("requirements/fpga/selected.json", b"[]"),
        ("evidence/fpga/serial1.json", b"{}"),
        ("requirements/acceptance/registration.json", b"[]"),
        ("evidence/acceptance/low.json", b"{}"),
        ("materials/stock.json", b"{}"),
        ("materials/paths.json", b"{}"),
        ("electronics/components/R.component.json", br#"{"schema":"ailuros.component/1"}"#),
        ("electronics/components/change.substitution.json", b"[]"),
        ("experiments/thermal.plate.study.json", b"[]"),
        ("experiments/thermal.plate.field.json", b"[]"),
        ("experiments/plate.mount.json", b"{}"),
        ("experiments/plate.mount-fields.json", b"{}"),
        ("release/plate.step", BRACKET_STEP.as_bytes()),
        ("bench/cables.json", b"{}"),
        ("assembly/routing.json", b"{}"),
        ("materials/layups.json", b"[]"),
        (
            "assembly/board-measurements.json",
            br#"{"schema":"ailuros.board-measurements/2"}"#,
        ),
        (
            "assembly/service.json",
            br#"{"schema":"ailuros.service/1","placements":[]}"#,
        ),
        // Material evidence: a table without its units, metadata with no bounds, and a file of
        // another kind under the evidence folder.
        (
            "evidence/materials/coupon-c1.csv",
            b"sample_id,length,width,thickness,mass\nC1,100,20,2,10\n",
        ),
        ("evidence/materials/coupon-c1.json", b"{\"source\": \"synthetic\"}"),
        ("evidence/materials/coupon-c1.xlsx", b"PK"),
        // A delivery that is not IPC-2581 XML, and a delivery record that is no JSON object.
        (
            "release/divider.xml",
            b"<?xml version=\"1.0\"?><Gerber/>",
        ),
        ("release/delivery.json", b"[]"),
        // A drawing whose drawn length was edited by hand: 79 mm drawn over an 80 mm edge.
        ("release/carrier.svg", CARRIER_DRAWING_EDITED.as_bytes()),
        // A rating-check record of another schema.
        (
            "experiments/compiled.rating-checks.json",
            b"{\"schema\": \"ailuros.recipe/1\", \"checks\": []}",
        ),
        ("bench/power.json", b"{\"schema\": \"lince.bench-power/9\"}"),
        ("assembly/system.json", b"{\"schema\": \"lince.system/9\"}"),
        // A solid record of another schema, and one whose part is not the part its path names.
        (
            "mechanical/plate.solid.json",
            b"{\"schema\": \"ailuros.features/1\", \"part\": \"plate\"}",
        ),
        ("mechanical/lid.solid.json", PLATE_RECORD.as_bytes()),
        // Not ISO 10303-21 text: an STL kept under the import folder is refused, not imported.
        ("mechanical/imports/bracket.step", b"solid bracket\nendsolid bracket\n"),
        ("mechanical/imports/bracket.json", BRACKET_STEP.as_bytes()),
        // An export is AP242: an AP214 file at an export path is refused by its schema.
        ("mechanical/plate.step", BRACKET_STEP.as_bytes()),
        ("mechanical/parts/plate.step", PLATE_AP242.as_bytes()),
        // A 3MF build is a package: neither STL text nor a ZIP cut short reads.
        ("mechanical/plate.3mf", b"solid plate\nendsolid plate\n"),
        ("mechanical/lid.3mf", &build[..build.len() - 8]),
        ("electronics/schema1/b43.json", b"{\"schema\": 1}"),
        (
            "mechanical/opening.json",
            b"{\"occurrence\": \"head-test\", \"frame\": \"board-top\", \"port\": \"sense\", \
              \"opening_centre_x_mm\": 10, \"opening_width_mm\": 6, \"plug_width_mm\": 5, \
              \"extra\": 1}",
        ),
        (
            "assembly/removals.json",
            b"{\"schema\": \"ailuros.removals/1\", \"removals\": [], \"extra\": 1}",
        ),
        (
            "firmware/head/installation.json",
            b"{\"schema\": \"ailuros.firmware-installation/1\", \"enabled\": true}",
        ),
        (
            "firmware/head/enrollment.json",
            b"{\"schema\": \"ailuros.firmware-enrollment/1\", \"private_key\": \"k\"}",
        ),
        (
            "bench/devices.json",
            b"{\"schema\": \"lince.bench-devices/1\", \"bindings\": 3}",
        ),
        ("electronics/Head.kicad_pro", b"{ not json"),
        (
            "electronics/Head.kicad_sch",
            b"(kicad_pcb (version 20250114))",
        ),
        (
            "electronics/divider.kicad_pcb",
            b"(kicad_sch (version 20250114))",
        ),
        ("electronics/Head.kicad_sym", b"(footprint \"R\")"),
        (
            "electronics/Ailuros.pretty/R_Test.kicad_mod",
            b"(kicad_pcb)",
        ),
        ("electronics/sym-lib-table", b"(kicad_sch)"),
        ("bench/layout.json", b"[]"),
        ("bench/contacts.csv", b"part,pin,socket\nR1,1,A1\nR2,1,A1\n"),
        ("assembly/bindings.json", b"{\"bindings\": []}"),
        (
            "assembly/model-selections.json",
            b"{\"schema\": \"ailuros.model-selections/9\"}",
        ),
        ("experiments/Head.json", b"{\"probes\": []}"),
        ("requirements/dependencies.json", b"[]"),
        ("requirements/decisions.json", b"\"decisions\""),
        ("materials/copper.json", b"{"),
        ("mechanical/Head.json", b"{\"features\": []}"),
        ("assembly/scene.json", b"{\"schema\": \"ailuros.scene/1\"}"),
        (
            "assembly/connectors.json",
            b"{\"schema\": \"ailuros.connectors/1\", \"connectors\": 3}",
        ),
        ("electronics/parts/Diodes/LED-RED-0603/closure.json", b"{}"),
        (
            "requirements/requirements.json",
            b"{\"schema\": \"ailuros.requirements/1\", \"requirements\": 3}",
        ),
        (
            "electronics/parts/Diodes/LED-RED-0603/LED_0603_Round.wrl",
            b"solid body",
        ),
    ];
    let mut refused: BTreeSet<&'static str> = BTreeSet::new();
    for &(path, bytes) in broken {
        let handler = registry.handler(path).expect("a family claims the path");
        refused.insert(handler.family().id);
        let why = registry
            .validate(path, bytes)
            .expect_err("a broken member is refused");
        assert!(
            why.to_string().contains(path),
            "{path}: the refusal names the file: {why}"
        );
    }
    assert_eq!(refused, every, "every family refused a broken member");

    // A path no family claims is a complete answer: kept intact, read-only, with a reason.
    for path in [
        "experiments/divider.cir",
        "evidence/notes.md",
        "vendor/blob.bin",
    ] {
        assert!(registry.handler(path).is_none(), "{path} is unfamiliar");
        assert!(registry.validate(path, b"\x00 anything").is_ok());
        assert!(
            matches!(registry.support(path, b"x"), Support::ReadOnly { reason } if reason.contains(path)),
            "{path} is read-only with its reason"
        );
    }

    // The published card opens with every member claimed or kept, and nothing executed.
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let listed = Session::inspect(&mut archive, Limits::DEFAULT).expect("the card inspects");
    for file in &listed.files {
        assert_eq!(
            file.family,
            registry.family_of(&file.path),
            "{} is listed under the family that claims it",
            file.path
        );
    }
}

/// The parts fixture's red LED, fetched from a catalogue built in a scratch directory and packed
/// as the closure a project keeps.
/// One installation from `firmware/head/`, as `lince_ailuros::firmware::origin` writes it.
const FIRMWARE_INSTALLATION: &str = r#"{
  "schema": "ailuros.firmware-installation/1",
  "project": "Head",
  "placement": "head-test",
  "folder": "head",
  "revision": "rev-1",
  "board_revision": { "label": "head-c3 r2", "sha384": "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd" },
  "artifact_fingerprint": "f1",
  "chip": "esp32c3",
  "device_mac": "aa:bb",
  "images": [[0, "abababababababababababababababababababababababababababababababababababababababababababababababab"], [65536, "abababababababababababababababababababababababababababababababababababababababababababababababab"]],
  "started": "app_main started",
  "authorized": "probed",
  "evidence": "written",
  "at": "t"
}
"#;

/// One enrollment from `firmware/head/`, as `lince_ailuros::firmware::origin` writes it.
const FIRMWARE_ENROLLMENT: &str = r#"{
  "schema": "ailuros.firmware-enrollment/1",
  "project": "Head",
  "placement": "head-test",
  "folder": "head",
  "revision": "rev-1",
  "board_revision": { "label": "head-c3 r2", "sha384": "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd" },
  "device_uid": "e_a",
  "device_revision": 3,
  "public_key": "pk",
  "authorized": "this Cell",
  "evidence": "saved",
  "at": "t"
}
"#;

/// One camera bound at placement `p1`, as `lince_ailuros::bench::Bindings::bytes` writes it.
const BENCH_DEVICES: &str = r#"{
  "schema": "lince.bench-devices/1",
  "bindings": [
    {
      "placement": "p1",
      "device": "e_1",
      "unit": "A",
      "signal": "r_e_1",
      "kind": "camera",
      "session": 1,
      "retention": "nothing"
    }
  ],
  "interfaces": [
    {
      "placement": "p1",
      "kind": "camera",
      "content_type": "image/jpeg",
      "max_age_ms": 100,
      "max_frame": [
        1920,
        1080
      ]
    }
  ]
}
"#;

fn kept_led() -> lince_ecad::catalogue::Package {
    use lince_ecad::catalogue::Catalogue;
    let dir = tempfile::tempdir().expect("a scratch directory");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime for the catalogue");
    runtime.block_on(async {
        fixture::build(dir.path()).await.expect("the parts fixture builds");
        let mut catalogue = Catalogue::open(
            &dir.path().join("parts.kicad_dbl"),
            fixture::profile().expect("the fixture profile"),
            fixture::roots(dir.path()),
        )
        .await
        .expect("the catalogue opens");
        let fetched = catalogue
            .fetch("Diodes", "LED-RED-0603")
            .await
            .expect("the LED fetches");
        catalogue.close().await.expect("the catalogue closes");
        fetched.package()
    })
}

#[test]
fn equivalent_contact_tables_still_have_independent_findings_and_digests() {
    use lince_ailuros_package::Role;

    let home = tempfile::tempdir().unwrap();
    let (mut session, _) = Session::new_project_in(home.path(), "Lab", Seed::Sheet).unwrap();
    let table = b"part,pin,socket\nR1,1,A1\nR2,1,B1\n";
    let collision = b"part,pin,socket\nR1,1,A1\nR2,1,A1\n";
    let registry = Registry::standard();
    let paths: Vec<_> = (0..100)
        .map(|i| format!("bench/{i:02}/contacts.csv"))
        .collect();
    for path in &paths {
        session
            .stage_source(path, table.to_vec(), Role::Source)
            .unwrap();
    }
    let clean = session.check(None).unwrap();
    for i in [53, 77] {
        session
            .stage_source(&paths[i], collision.to_vec(), Role::Source)
            .unwrap();
    }
    let changed = session.check(None).unwrap();
    for (i, path) in paths.iter().enumerate() {
        let object = ObjectRef::source(session.project(), path).unwrap();
        let broken = matches!(i, 53 | 77);
        let bytes = session.bytes_of(path).unwrap();
        assert_eq!(registry.validate(path, bytes).is_err(), broken);
        assert_eq!(
            matches!(registry.support(path, bytes), Support::Writable),
            !broken
        );
        assert_eq!(clean.read[path] != changed.read[path], broken);
        assert_eq!(changed.read[path], session.sources()[path].digest);
        let findings: Vec<_> = changed
            .findings
            .iter()
            .filter(|f| f.objects.as_slice() == std::slice::from_ref(&object))
            .collect();
        assert!(findings.iter().all(|f| f.text.contains(path)));
        let ids: Vec<_> = findings.iter().map(|f| f.id).collect();
        if broken {
            assert_eq!(
                ids,
                [
                    "sources.valid.failed",
                    "sources.familiar.passed",
                    "sources.writable.blocked"
                ]
            );
            assert!(findings[0].text.contains("socket A1 already holds R1.1"));
        } else {
            assert_eq!(
                ids,
                [
                    "sources.valid.passed",
                    "sources.familiar.passed",
                    "sources.writable.passed"
                ]
            );
        }
    }
    for i in [53, 77] {
        session
            .stage_source(&paths[i], table.to_vec(), Role::Source)
            .unwrap();
    }
    let restored = session.check(None).unwrap();
    assert_eq!(restored.read, clean.read);
    assert_eq!(restored.findings, clean.findings);
}

#[test]
fn unfamiliar_contact_names_survive_a_real_edit_and_a_clean_reopen() {
    use lince_ailuros_package::Role;
    use lince_ailuros_project::session::{Edit, Expectation};

    let registry = Registry::standard();
    let path = "bench/custom-contacts.csv";
    let contacts = "bench/fixture/contacts.csv";
    let table = b"part,pin,socket\nR1,1,A1\n";
    let opaque = b"\xffopaque\0data";
    assert!(registry.handler(path).is_none());
    assert!(matches!(
        registry.support(path, opaque),
        Support::ReadOnly { .. }
    ));
    assert_eq!(
        registry.handler(contacts).unwrap().family().id,
        "bench-contacts"
    );
    for invalid in [
        b"part, pin,socket\n".as_slice(),
        b"part,pin,socket\nR1,1,A1,\n",
    ] {
        assert!(lince_ailuros_project::bench::Contacts::read(invalid).is_err());
        assert!(registry.validate(contacts, invalid).is_err());
        assert!(matches!(
            registry.support(contacts, invalid),
            Support::ReadOnly { .. }
        ));
    }
    let output = tempfile::tempdir().unwrap();
    let file = output.path().join("Lab.ailuros");
    let digest = {
        let home = tempfile::tempdir().unwrap();
        let (mut session, _) = Session::new_project_in(home.path(), "Lab", Seed::Sheet).unwrap();
        let edit = |name: &str| Edit::Source {
            path: name.into(),
            bytes: table.to_vec(),
        };
        assert!(session.preview(&edit(path)).is_err());
        session
            .stage_source(path, opaque.to_vec(), Role::Source)
            .unwrap();
        let digest = session.sources()[path].digest.clone();
        let preview = session.preview(&edit(contacts)).unwrap();
        session.apply(preview).unwrap();
        assert!(
            session
                .save_revision(&file, Expectation::absent())
                .unwrap()
                .receipt()
                .is_some()
        );
        digest
    };
    let other = tempfile::tempdir().unwrap();
    let mut archive = Archive::open_path(&file).unwrap();
    let (session, _) = Session::open_in(other.path(), &mut archive, Limits::DEFAULT).unwrap();
    assert_eq!(session.bytes_of(path), Some(opaque.as_slice()));
    assert_eq!(session.sources()[path].digest, digest);
    assert_eq!(session.bytes_of(contacts), Some(table.as_slice()));
    let object = ObjectRef::source(session.project(), path).unwrap();
    assert!(
        session
            .check(None)
            .unwrap()
            .findings
            .iter()
            .any(|finding| finding.id == "sources.familiar.inconclusive"
                && finding.objects == [object.clone()])
    );
}
