//! Package.lingua: every supported source family is registered against the one writer that
//! writes it. A writable family round-trips through that writer — saved, reopened by a fresh
//! session, validated by its own reader and carrying the change — and a family with no writer is
//! refused for writing by name.

#[path = "../../ecad/tests/support/parts.rs"]
mod fixture;

use std::collections::BTreeMap;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::dependencies::Item;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::Archive;
use lince_ailuros_package::write::Expectation;
use lince_ailuros_project::bench::{Command, Contacts, LayoutDoc, Surface};
use lince_ailuros_project::bindings::{Bindings, Change as BindingChange};
use lince_ailuros_project::objects::{Discipline, ObjectRef};
use lince_ailuros_project::session::{Edit, Session, Staged};
use lince_ailuros_project::sources::{FamilyWriter, ModelSelection, Registry, Support};
use lince_ailuros_project::{Error, connectors, dependencies};
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::edit::{Change, Edit as KicadEdit, Target};
use lince_ecad::kicad::footprint::FootprintFile;
use lince_ecad::kicad::library_table::{LibraryTable, TableKind};
use lince_ecad::kicad::symbol::{ElectricalType, PinDraft, SymbolDraft, SymbolLibrary};
use lince_ecad::kicad::sheet::SheetFile;
use tempfile::tempdir;

/// One camera bound at placement `p1`, in the form `lince_ailuros::bench::Bindings` writes it.
const BENCH_DEVICES: &str = r#"{
  "schema": "lince.bench-devices/1",
  "bindings": [
    { "placement": "p1", "device": "e_1", "unit": "A", "signal": "r_e_1", "kind": "camera",
      "session": 1, "retention": "nothing" }
  ],
  "interfaces": [
    { "placement": "p1", "kind": "camera", "content_type": "image/jpeg", "max_age_ms": 100,
      "max_frame": [1920, 1080] }
  ]
}
"#;

/// One installation from `firmware/head/`, as `lince_ailuros::firmware::origin` writes it.
const FIRMWARE_INSTALLATION: &str = r#"{
  "schema": "ailuros.firmware-installation/1",
  "project": "Divider",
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
  "project": "Divider",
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

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/ailuros/examples/Divider.ailuros"
);

/// A JSON writer for the disciplines whose editors live outside this crate: it sets the
/// `revision` field of the document an [`Edit::Material`] names and writes it back, so the test
/// proves the registry plumbing with bytes the family's own reader must still accept.
fn json_writer(
    edit: &Edit,
    staged: &BTreeMap<String, Staged>,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    let Edit::Material { region, revision } = edit else {
        return Ok(BTreeMap::new());
    };
    let path = region.path().expect("a source region").to_owned();
    let bytes = &staged[&path].bytes;
    // A file that is not JSON gets the revision appended, so a registry that let this writer
    // through would be caught changing a file it does not own.
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        let mut appended = bytes.clone();
        appended.extend_from_slice(revision.as_bytes());
        return Ok(BTreeMap::from([(path, appended)]));
    };
    value["revision"] = serde_json::Value::from(revision.as_str());
    let mut text = serde_json::to_string_pretty(&value).expect("JSON writes");
    text.push('\n');
    Ok(BTreeMap::from([(path, text.into_bytes())]))
}

/// A new two-pad footprint, named as its file is, so KiCad finds it in `Ailuros.pretty`.
const C_TEST_FOOTPRINT: &str = r#"(footprint "C_Test" (version 20260206) (generator "lince")
  (layer "F.Cu")
  (property "Reference" "REF**" (at 0 2 0) (layer "F.SilkS")
    (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "C_Test" (at 0 -4.54 0) (layer "F.Fab")
    (effects (font (size 1 1) (thickness 0.15))))
  (attr smd)
  (pad "1" smd rect (at 0 0) (size 1.2 1.2) (layers "F.Cu" "F.Paste" "F.Mask"))
  (pad "2" smd rect (at 0 -2.54) (size 1.2 1.2) (layers "F.Cu" "F.Paste" "F.Mask")))
"#;

/// The folder the parts fixture's red LED is kept in.
const KEPT: &str = "electronics/parts/Diodes/LED-RED-0603/";

/// The parts fixture's red LED, fetched from a catalogue built in a scratch directory and packed
/// as the closure a project keeps.
fn kept_led() -> lince_ecad::catalogue::Package {
    use lince_ecad::catalogue::Catalogue;
    let dir = tempdir().expect("a scratch directory");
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

fn json(schema: &str, list: &str) -> Vec<u8> {
    format!("{{\n  \"schema\": \"{schema}\",\n  \"{list}\": []\n}}\n").into_bytes()
}

fn apply(session: &mut Session, edit: &Edit) -> Vec<String> {
    let preview = session
        .preview(edit)
        .unwrap_or_else(|why| panic!("{edit:?} previews: {why}"));
    let sources = preview.sources.clone();
    session.apply(preview).expect("the preview applies");
    sources
}

#[test]
fn every_family_has_one_writer_and_a_family_without_one_is_refused_by_name() {
    let registry = Registry::standard();
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let project = session.project().clone();

    // Before any discipline writer is installed, only the native codecs write.
    for family in registry.families() {
        match (
            lince_ailuros_project::sources::family_writer(family.id),
            session.writer_of(family.id),
        ) {
            (Some(FamilyWriter::Native(edit)), Ok(writer)) => {
                assert_eq!(writer, FamilyWriter::Native(edit), "{}", family.id)
            }
            (
                Some(FamilyWriter::Installed(discipline)),
                Err(Error::Unsupported { what, reason }),
            ) => {
                assert_eq!(what, family.id);
                assert!(
                    reason.contains(&discipline.to_string()) && reason.contains("read-only"),
                    "{reason}"
                );
            }
            (None, Err(Error::Unsupported { what, reason })) => {
                assert_eq!(what, family.id);
                assert!(reason.contains("read-only"), "{reason}");
            }
            (registered, found) => {
                panic!(
                    "{}: registered {registered:?}, answered {found:?}",
                    family.id
                )
            }
        }
    }
    // A binding edit with no assembly writer installed is refused, naming the family.
    let refused = session.preview(&Edit::Binding(BindingChange::Rename {
        occurrence: "head-test".to_owned(),
        from: "sense".to_owned(),
        to: "sense-2".to_owned(),
    }));
    assert!(
        matches!(&refused, Err(Error::Unsupported { reason, .. }) if reason.contains("assembly-bindings")),
        "{refused:?}"
    );

    // Install the discipline writers: this crate's own for the bench and the bindings, and a JSON
    // writer for the disciplines whose editors live elsewhere.
    session.install_writer(Discipline::Bench, lince_ailuros_project::bench::writer);
    session.install_writer(
        Discipline::Assembly,
        lince_ailuros_project::bindings::writer,
    );
    for discipline in [
        Discipline::Experiments,
        Discipline::Materials,
        Discipline::Mechanical,
        Discipline::Electronics,
    ] {
        session.install_writer(discipline, json_writer);
    }
    for (path, bytes) in [
        (
            "bench/layout.json",
            LayoutDoc::new("divider board", 2_540_000)
                .write()
                .expect("a layout writes"),
        ),
        (
            "experiments/head.json",
            json("ailuros.experiment/1", "probes"),
        ),
        (
            "materials/copper.json",
            json("ailuros.materials/1", "properties"),
        ),
        (
            "mechanical/lamp.json",
            json("ailuros.features/1", "features"),
        ),
    ] {
        session
            .stage_source(path, bytes, Role::Source)
            .unwrap_or_else(|why| panic!("{path} stages: {why}"));
    }

    // Every family now answers with its writer, or is refused by name.
    let mut written: BTreeMap<&'static str, String> = BTreeMap::new();
    for family in registry.families() {
        let Ok(writer) = session.writer_of(family.id) else {
            let refused = session.writer_of(family.id).unwrap_err();
            assert_eq!(family.id, "kicad-project", "{refused:?}");
            continue;
        };
        let edit = match (family.id, writer) {
            ("kicad-sheet", FamilyWriter::Native("sheet")) => {
                let sheet = SheetFile::parse(
                    "divider.kicad_sch",
                    session
                        .bytes_of("electronics/divider.kicad_sch")
                        .expect("the sheet"),
                )
                .expect("the sheet parses");
                Edit::Sheet(KicadEdit {
                    file: "divider.kicad_sch".to_owned(),
                    target: Target::SymbolProperty {
                        uuid: sheet.symbol_by_reference("R2").expect("R2").uuid.clone(),
                        key: "Value".to_owned(),
                    },
                    change: Change::SetProperty {
                        value: "2k2".to_owned(),
                    },
                })
            }
            // New component: a symbol, a footprint file and the nickname, through the same codec.
            ("kicad-symbol-library", FamilyWriter::Native("sheet")) => Edit::Sheet(KicadEdit {
                file: "Ailuros.kicad_sym".to_owned(),
                target: Target::Root,
                change: Change::AddLibrarySymbol {
                    draft: SymbolDraft {
                        name: "C_Test".to_owned(),
                        reference: "C".to_owned(),
                        value: "100n".to_owned(),
                        body: None,
                        hide_pin_names: true,
                        hide_pin_numbers: false,
                        pins: ["1", "2"]
                            .into_iter()
                            .zip([0, -2_540_000])
                            .map(|(number, y)| PinDraft {
                                number: number.to_owned(),
                                name: "~".to_owned(),
                                electrical: ElectricalType::Passive,
                                at: [0, y],
                                orientation_mdeg: 90_000,
                                length: 1_270_000,
                                unit: 1,
                                alternates: Vec::new(),
                                hidden: false,
                            })
                            .collect(),
                        properties: Vec::new(),
                    },
                    uuid: "9a510d2b-744a-40a6-aaeb-000000000900".to_owned(),
                },
            }),
            ("kicad-footprint", FamilyWriter::Native("sheet")) => Edit::Sheet(KicadEdit {
                file: "Ailuros.pretty/C_Test.kicad_mod".to_owned(),
                target: Target::Root,
                change: Change::AddLibraryFootprint {
                    text: C_TEST_FOOTPRINT.to_owned(),
                },
            }),
            // The card's table already resolves the nickname to the project library: registering
            // it again is admitted and leaves the table as it was.
            ("kicad-library-table", FamilyWriter::Native("sheet")) => Edit::Sheet(KicadEdit {
                file: "fp-lib-table".to_owned(),
                target: Target::Root,
                change: Change::RegisterLibrary {
                    kind: TableKind::Footprint,
                },
            }),
            ("kicad-board", FamilyWriter::Native("sheet")) => Edit::Sheet(KicadEdit {
                file: "divider.kicad_pcb".to_owned(),
                target: Target::Placement {
                    uuid: "9a510d2b-744a-40a6-aaeb-000000000100".to_owned(),
                },
                change: Change::MoveFootprint {
                    to: [11_000_000, 5_000_000],
                    rotation_mdeg: 0,
                    side: lince_ecad::kicad::Side::Front,
                },
            }),
            ("assembly-connectors", FamilyWriter::Native("connectors")) => {
                // A connector belongs to a design the scene already holds.
                let design = lince_scene::ids::RevisionId::generate();
                apply(
                    &mut session,
                    &Edit::Scene(vec![lince_scene::doc::DocOp::Define {
                        key: design,
                        definition: lince_scene::doc::Definition {
                            part: lince_scene::ids::ObjectId::generate(),
                            name: "Sense head".into(),
                            kind: lince_scene::doc::DefinitionKind::Part,
                            source: None,
                            requires: Vec::new(),
                            local_only: false,
                            slots: BTreeMap::new(),
                        },
                    }]),
                );
                let evidence = connectors::Evidence {
                    source: "supplier datasheet 7a".to_owned(),
                    revision: 1,
                };
                let zero = connectors::Exact(lince_scene::doc::Decimal {
                    mantissa: 0,
                    scale: 0,
                });
                Edit::Connector(connectors::Change::Define(connectors::Connector {
                    design,
                    name: "P1".to_owned(),
                    gender: connectors::Gender::Plug,
                    keyed: true,
                    frame: connectors::Frame {
                        origin: [zero; 3],
                        turn: [zero; 3],
                    },
                    contacts: connectors::parse_contacts(
                        "1 V5 supply current=0.80 A; 2 GND return",
                        &evidence,
                    )
                    .expect("the contacts read"),
                }))
            }
            ("assembly-scene", FamilyWriter::Native("scene")) => {
                Edit::Scene(vec![lince_scene::doc::DocOp::Define {
                    key: lince_scene::ids::RevisionId::generate(),
                    definition: lince_scene::doc::Definition {
                        part: lince_scene::ids::ObjectId::generate(),
                        name: "Divider plate".into(),
                        kind: lince_scene::doc::DefinitionKind::Part,
                        source: None,
                        requires: Vec::new(),
                        local_only: false,
                        slots: BTreeMap::new(),
                    },
                }])
            }
            ("assembly-model-selections", FamilyWriter::Native("model")) => Edit::Model {
                occurrence: "head-test".to_owned(),
                selection: ModelSelection {
                    occurrence: "head-test".to_owned(),
                    variant: "3-pin".to_owned(),
                    interface_revision: "1".to_owned(),
                    model: "divider-connector".to_owned(),
                    model_revision: "1".to_owned(),
                    file: "experiments/j1.json".to_owned(),
                    ports: BTreeMap::from([("p2".to_owned(), "sense".to_owned())]),
                    overrides: BTreeMap::new(),
                },
            },
            (
                "dependency-inventory" | "requirement-decisions",
                FamilyWriter::Native("dependency"),
            ) => Edit::Dependency(dependencies::Change::Add(Box::new(Item {
                affects: vec!["repeat operating point".to_owned()],
                alternative: None,
                digest_scope: None,
                id: format!("tool-for-{}", family.id),
                included: false,
                kind: "external-tool".to_owned(),
                license: "BSD-3-Clause".to_owned(),
                origin: "https://example.invalid/tool".to_owned(),
                reason: None,
                redistribution: "tool excluded".to_owned(),
                revision: "1".to_owned(),
                sha256: None,
                source: "https://example.invalid/tool".to_owned(),
            }))),
            ("bench-contacts", FamilyWriter::Installed(Discipline::Bench)) => {
                Edit::Bench(Command::Occupy {
                    part: "R3".to_owned(),
                    pin: "1".to_owned(),
                    socket: "E9".to_owned(),
                })
            }
            ("bench-layout", FamilyWriter::Installed(Discipline::Bench)) => {
                Edit::Bench(Command::DefineHole {
                    name: "E9".to_owned(),
                    group: "row9".to_owned(),
                    at: [10_160_000, 20_320_000],
                    surface: Surface::Breadboard,
                })
            }
            ("assembly-bindings", FamilyWriter::Installed(Discipline::Assembly)) => {
                Edit::Binding(BindingChange::Rename {
                    occurrence: "head-test".to_owned(),
                    from: "sense".to_owned(),
                    to: "sense-2".to_owned(),
                })
            }
            (
                "experiment-recipe" | "material-set" | "mechanical-features",
                FamilyWriter::Installed(_),
            ) => {
                let path = match family.id {
                    "experiment-recipe" => "experiments/head.json",
                    "material-set" => "materials/copper.json",
                    _ => "mechanical/lamp.json",
                };
                Edit::Material {
                    region: ObjectRef::source(&project, path).expect("complete"),
                    revision: format!("{}-2", family.id),
                }
            }
            // A kept supplier part: its closure, then one of the files it packs, each written
            // whole through `Edit::Source`.
            ("kept-part", FamilyWriter::Native("source")) => Edit::Source {
                path: format!("{KEPT}closure.json"),
                bytes: kept_led().save().expect("the closure saves"),
            },
            ("kept-part-file", FamilyWriter::Native("source")) => {
                let closure = format!("{KEPT}closure.json");
                let mut edits = Vec::new();
                if session.bytes_of(&closure).is_none() {
                    edits.push(Edit::Source {
                        path: closure,
                        bytes: kept_led().save().expect("the closure saves"),
                    });
                }
                let (_, model) = fixture::FILES
                    .iter()
                    .find(|(at, _)| *at == "3dmodels/Lince_Round.3dshapes/LED_0603_Round.wrl")
                    .expect("the fixture holds the LED's model");
                edits.push(Edit::Source {
                    path: format!("{KEPT}LED_0603_Round.wrl"),
                    bytes: model.as_bytes().to_vec(),
                });
                Edit::Batch(edits)
            }
            // The first bench binding, written whole through `Edit::Source`.
            ("bench-devices", FamilyWriter::Native("source")) => Edit::Source {
                path: "bench/devices.json".to_owned(),
                bytes: BENCH_DEVICES.as_bytes().to_vec(),
            },
            // A firmware installation and an enrollment, each written whole through
            // `Edit::Source`, in the fields Devices routed.
            // The removal steps, written whole through `Edit::Source`.
            ("assembly-removals", FamilyWriter::Native("source")) => Edit::Source {
                path: "assembly/removals.json".to_owned(),
                bytes: b"{\n  \"removals\": [],\n  \"schema\": \"ailuros.removals/1\"\n}\n"
                    .to_vec(),
            },
            // The housing opening, the example's file with its centre moved by one millimetre.
            ("mechanical-opening", FamilyWriter::Native("source")) => Edit::Source {
                path: "mechanical/opening.json".to_owned(),
                bytes: b"{\n  \"occurrence\": \"head-test\",\n  \"frame\": \"board-top\",\n  \
                    \"port\": \"sense\",\n  \"opening_centre_x_mm\": 11,\n  \
                    \"opening_width_mm\": 6,\n  \"plug_width_mm\": 5\n}\n"
                    .to_vec(),
            },
            // A schema 1 original, kept whole as a conversion keeps it.
            ("ecad-schema1", FamilyWriter::Native("source")) => Edit::Source {
                path: "electronics/schema1/b43.json".to_owned(),
                bytes: include_bytes!("../../ecad/tests/fixtures/b43.json").to_vec(),
            },
            ("firmware-installation", FamilyWriter::Native("source")) => Edit::Source {
                path: "firmware/head/installation.json".to_owned(),
                bytes: FIRMWARE_INSTALLATION.as_bytes().to_vec(),
            },
            ("firmware-enrollment", FamilyWriter::Native("source")) => Edit::Source {
                path: "firmware/head/enrollment.json".to_owned(),
                bytes: FIRMWARE_ENROLLMENT.as_bytes().to_vec(),
            },
            // A requirement attached through its own change, written by this crate.
            ("requirement-set", FamilyWriter::Native("requirement")) => {
                Edit::Requirement(lince_ailuros_project::requirements::Change::Add(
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
            }
            (id, writer) => panic!("{id} answers an unexpected writer {writer:?}"),
        };
        let sources = apply(&mut session, &edit);
        let path = sources
            .iter()
            .find(|path| registry.family_of(path) == Some(family.id))
            .unwrap_or_else(|| panic!("{}: the edit restaged {sources:?}", family.id))
            .clone();
        written.insert(family.id, path);
    }
    assert_eq!(
        written.len(),
        25,
        "twenty-five families have a writer: {written:?}"
    );

    // A native family's file is refused by name to an installed writer that is not its own.
    let refused = session.preview(&Edit::Material {
        region: ObjectRef::source(&project, "electronics/Ailuros.pretty/R_Test.kicad_mod")
            .expect("complete"),
        revision: "x".to_owned(),
    });
    assert!(
        matches!(&refused, Err(Error::Unsupported { what, reason })
            if what.contains("R_Test.kicad_mod") && reason.contains("kicad-footprint")),
        "{refused:?}"
    );
    // And a native family is not written by a discipline writer that happens to be installed.
    let refused = session.preview(&Edit::Material {
        region: ObjectRef::source(&project, "electronics/divider.kicad_sch").expect("complete"),
        revision: "x".to_owned(),
    });
    assert!(
        matches!(&refused, Err(Error::Unsupported { reason, .. })
            if reason.contains("kicad-sheet") && reason.contains("native sheet codec")),
        "{refused:?}"
    );

    // Every written family round-trips: saved, reopened by a fresh session, read by its family.
    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Divider.ailuros");
    session
        .save_revision(&destination, Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt");
    let mut archive = Archive::open_path(&destination).expect("the saved revision opens");
    let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
    for (family, path) in &written {
        let bytes = reopened
            .bytes_of(path)
            .unwrap_or_else(|| panic!("{family}: {path} travelled"));
        assert_eq!(Some(bytes), session.bytes_of(path), "{path}: byte for byte");
        registry
            .validate(path, bytes)
            .unwrap_or_else(|why| panic!("{family}: {path} validates: {why}"));
        assert_eq!(registry.support(path, bytes), Support::Writable, "{path}");
    }
    let read = |path: &str| reopened.bytes_of(path).expect("present").to_vec();
    let sheet = SheetFile::parse("divider.kicad_sch", &read("electronics/divider.kicad_sch"))
        .expect("the sheet parses");
    assert_eq!(sheet.symbol_by_reference("R2").expect("R2").value, "2k2");
    let board = BoardFile::parse("divider.kicad_pcb", &read("electronics/divider.kicad_pcb"))
        .expect("the board parses");
    let j1 = board
        .placements()
        .iter()
        .find(|p| p.reference() == Some("J1"))
        .expect("J1");
    assert_eq!(j1.at, [11_000_000, 5_000_000]);
    let selections = lince_ailuros_project::sources::read_model_selections(&read(
        &written["assembly-model-selections"],
    ))
    .expect("the selections read");
    assert_eq!(selections[0].ports["p2"], "sense");
    let inventory =
        lince_ailuros_package::Inventory::from_json(&read(&written["dependency-inventory"]))
            .expect("the inventory reads");
    assert!(
        inventory
            .items
            .iter()
            .any(|item| item.id == "tool-for-dependency-inventory")
    );
    let contacts = Contacts::read(&read("bench/contacts.csv")).expect("the contacts read");
    assert!(
        contacts
            .rows()
            .iter()
            .any(|row| row.part == "R3" && row.socket == "E9")
    );
    let library = SymbolLibrary::parse("Ailuros.kicad_sym", &read("electronics/Ailuros.kicad_sym"))
        .expect("the library parses");
    assert!(library.symbol("C_Test").is_some(), "the new symbol travelled");
    let footprint = FootprintFile::parse(
        "Ailuros.pretty/C_Test.kicad_mod",
        &read("electronics/Ailuros.pretty/C_Test.kicad_mod"),
    )
    .expect("the new footprint parses");
    assert_eq!(footprint.footprint().name, "C_Test");
    let table = LibraryTable::parse("fp-lib-table", &read("electronics/fp-lib-table"))
        .expect("the table parses");
    assert_eq!(
        table.entry("Ailuros").map(|e| e.uri.as_str()),
        Some("${KIPRJMOD}/Ailuros.pretty")
    );
    let layout = LayoutDoc::read(&read("bench/layout.json")).expect("the layout reads");
    assert!(layout.holes.contains_key("E9"));
    let bindings = Bindings::read_one(&read("assembly/bindings.json")).expect("the binding reads");
    let record = bindings.records().next().expect("one record");
    assert_eq!(record.port, "sense-2");
    assert_eq!(
        record.symbol_uuid.as_deref(),
        Some("9a510d2b-744a-40a6-aaeb-000000000002"),
        "renaming the port keeps the symbol it is bound to"
    );
    for (family, path) in [
        ("experiment-recipe", "experiments/head.json"),
        ("material-set", "materials/copper.json"),
        ("mechanical-features", "mechanical/lamp.json"),
    ] {
        let value: serde_json::Value = serde_json::from_slice(&read(path)).expect("JSON");
        assert_eq!(value["revision"], format!("{family}-2"));
    }
}

fn sheet_value(session: &Session, reference: &str) -> String {
    SheetFile::parse(
        "divider.kicad_sch",
        session
            .bytes_of("electronics/divider.kicad_sch")
            .expect("the sheet"),
    )
    .expect("the sheet parses")
    .symbol_by_reference(reference)
    .expect("the symbol")
    .value
    .clone()
}

fn set_value(session: &Session, reference: &str, value: &str) -> Edit {
    let sheet = SheetFile::parse(
        "divider.kicad_sch",
        session
            .bytes_of("electronics/divider.kicad_sch")
            .expect("the sheet"),
    )
    .expect("the sheet parses");
    Edit::Sheet(KicadEdit {
        file: "divider.kicad_sch".to_owned(),
        target: Target::SymbolProperty {
            uuid: sheet
                .symbol_by_reference(reference)
                .expect("the symbol")
                .uuid
                .clone(),
            key: "Value".to_owned(),
        },
        change: Change::SetProperty {
            value: value.to_owned(),
        },
    })
}

/// 01-project: each discipline publishes its own change against the same selected revision, and
/// a change spanning disciplines is adopted all or nothing.
#[test]
fn each_discipline_publishes_alone_and_a_cross_discipline_change_is_all_or_nothing() {
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let (mut session, opened) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let selected = opened.base.clone().expect("the card is a saved revision");
    session.install_writer(Discipline::Bench, lince_ailuros_project::bench::writer);
    session.install_writer(
        Discipline::Assembly,
        lince_ailuros_project::bindings::writer,
    );
    let contacts = session
        .bytes_of("bench/contacts.csv")
        .expect("the bench map")
        .to_vec();
    let binding = session
        .bytes_of("assembly/bindings.json")
        .expect("the binding")
        .to_vec();

    // The bench publishes alone: only its own source changes, against the selected revision.
    let bench = session
        .preview(&Edit::Bench(Command::Vacate {
            part: "R2".to_owned(),
            pin: "2".to_owned(),
        }))
        .expect("the bench edit previews");
    let binding_first = session
        .preview(&Edit::Binding(BindingChange::Rename {
            occurrence: "head-test".to_owned(),
            from: "sense".to_owned(),
            to: "divided".to_owned(),
        }))
        .expect("the binding edit previews");
    assert_eq!(bench.base.as_ref(), Some(&selected));
    assert_eq!(bench.sources, vec!["bench/contacts.csv".to_owned()]);
    session.apply(bench).expect("the bench edit publishes");
    // The assembly preview was made before the bench published: it is refused with how to rebase,
    // and a fresh preview is still against the same selected revision.
    assert!(
        session.apply(binding_first).is_err(),
        "a preview older than the last publication is rebased, not applied"
    );
    let binding_preview = session
        .preview(&Edit::Binding(BindingChange::Rename {
            occurrence: "head-test".to_owned(),
            from: "sense".to_owned(),
            to: "divided".to_owned(),
        }))
        .expect("the binding edit previews again");
    assert_eq!(binding_preview.base.as_ref(), Some(&selected));
    assert_eq!(
        binding_preview.sources,
        vec!["assembly/bindings.json".to_owned()]
    );
    session
        .apply(binding_preview)
        .expect("the assembly edit publishes");
    assert_eq!(sheet_value(&session, "R2"), "1k", "the sheet is untouched");
    assert_ne!(
        session.bytes_of("bench/contacts.csv"),
        Some(contacts.as_slice())
    );
    assert_ne!(
        session.bytes_of("assembly/bindings.json"),
        Some(binding.as_slice())
    );
    session.undo().expect("the assembly edit is undone");
    session.undo().expect("the bench edit is undone");
    assert_eq!(
        session.bytes_of("bench/contacts.csv"),
        Some(contacts.as_slice())
    );
    assert_eq!(
        session.bytes_of("assembly/bindings.json"),
        Some(binding.as_slice())
    );

    // A change across three disciplines where one part cannot be written: nothing is staged.
    let sheet = session
        .bytes_of("electronics/divider.kicad_sch")
        .expect("the sheet")
        .to_vec();
    let refused = session.preview(&Edit::Batch(vec![
        set_value(&session, "R2", "2k2"),
        Edit::Binding(BindingChange::Rename {
            occurrence: "head-test".to_owned(),
            from: "sense".to_owned(),
            to: "divided".to_owned(),
        }),
        Edit::Bench(Command::Occupy {
            part: "R2".to_owned(),
            pin: "2".to_owned(),
            socket: "A1".to_owned(),
        }),
    ]));
    assert!(
        matches!(&refused, Err(Error::Refused(why)) if why.contains("R2.2")),
        "the part that cannot be written is named: {refused:?}"
    );
    assert_eq!(
        session.bytes_of("electronics/divider.kicad_sch"),
        Some(sheet.as_slice())
    );
    assert_eq!(
        session.bytes_of("bench/contacts.csv"),
        Some(contacts.as_slice())
    );
    assert_eq!(
        session.bytes_of("assembly/bindings.json"),
        Some(binding.as_slice())
    );

    // The same change, writable: one publication stages all three, one undo restores all three.
    let preview = session
        .preview(&Edit::Batch(vec![
            set_value(&session, "R2", "2k2"),
            Edit::Binding(BindingChange::Rename {
                occurrence: "head-test".to_owned(),
                from: "sense".to_owned(),
                to: "divided".to_owned(),
            }),
            Edit::Bench(Command::Vacate {
                part: "R2".to_owned(),
                pin: "2".to_owned(),
            }),
        ]))
        .expect("the cross-discipline change previews");
    assert_eq!(
        preview.sources,
        vec![
            "assembly/bindings.json".to_owned(),
            "bench/contacts.csv".to_owned(),
            "electronics/divider.kicad_sch".to_owned(),
        ]
    );
    let generation = session.generation();
    session.apply(preview).expect("it is adopted at once");
    assert_eq!(
        session.generation().0,
        generation.0 + 1,
        "one guarded edit, not three"
    );
    assert_eq!(sheet_value(&session, "R2"), "2k2");
    let rows = Contacts::read(session.bytes_of("bench/contacts.csv").expect("the map"))
        .expect("the map reads");
    assert_eq!(rows.socket_of("R2", "2"), None);
    session.undo().expect("the whole change is undone");
    assert_eq!(
        session.bytes_of("electronics/divider.kicad_sch"),
        Some(sheet.as_slice())
    );
    assert_eq!(
        session.bytes_of("bench/contacts.csv"),
        Some(contacts.as_slice())
    );
    assert_eq!(
        session.bytes_of("assembly/bindings.json"),
        Some(binding.as_slice())
    );
}
