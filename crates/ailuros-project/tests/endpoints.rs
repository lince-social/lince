//! 02, the cross-editor terminal identity: a placement's local key and its device's typed ports
//! become `lince_kernel::ports` endpoints, travel in `assembly/scene.json`, survive every unit
//! fitted at the placement, and resolve to the sheet pin, bench socket and board pad a binding
//! names.
//!
//! The expected answers are written here, not asked of the code under test: the kernel numbers
//! from the stated port order, the scene text of a file written before 02, and the Divider
//! card's own symbol, socket and pad identities as its files carry them.

use std::collections::BTreeMap;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::read::Archive;
use lince_ailuros_project::Error;
use lince_ailuros_project::bindings::{self, Association, Bindings, Change, Requirement};
use lince_ailuros_project::endpoints::{self, BoardPads, Editors, Link};
use lince_ailuros_project::scene;
use lince_ailuros_project::session::{Edit, Expectation, Session};
use lince_ailuros_project::units;
use lince_ecad::kicad::edit::{Change as SheetChange, Edit as SheetEdit, Target};
use lince_kernel::ports::{self as kernel, Data, DeviceId, End};
use lince_network_solver::domains::Domain;
use lince_scene::doc::{
    self, Definition, DefinitionKind, Direction, DocError, DocOp, Document, Interface, Placement,
    Port, Pose, TerminalKind,
};
use lince_scene::ids::{ObjectId, PortId, RevisionId, SlotId};
use lince_scene::model::Text;
use serde_json::{Value, json};
use tempfile::tempdir;

const KEY: &str = "head-test";

/// Four port ids, ascending: the order the interface keeps and the kernel numbers by.
fn port_ids() -> [PortId; 4] {
    let mut ids = [
        PortId::generate(),
        PortId::generate(),
        PortId::generate(),
        PortId::generate(),
    ];
    ids.sort();
    ids
}

/// Kernel 0 `sense` (electrical terminal), 1 `presence` (signal out, a truth value), 2 `frames`
/// (stream out) and 3 `setpoint` (signal in, in volts).
fn head_interface(ids: [PortId; 4]) -> Interface {
    Interface {
        revision: 1,
        ports: vec![
            Port::terminal(
                ids[0],
                Text::from("sense"),
                TerminalKind::Electrical,
                Text::from("divided voltage"),
            ),
            Port::directed(
                ids[1],
                Text::from("presence"),
                Direction::Output,
                Text::from("presence"),
            ),
            Port::stream(
                ids[2],
                Text::from("frames"),
                Direction::Output,
                Text::from("lince.frame/1"),
                Text::from("camera"),
            ),
            Port::directed(
                ids[3],
                Text::from("setpoint"),
                Direction::Input,
                Text::from("V"),
            ),
        ],
    }
}

fn definition(name: &str, kind: DefinitionKind) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    }
}

fn keyed(definition: RevisionId, key: &str) -> Placement {
    Placement {
        key: Some(Text::from(key)),
        ..Placement::new(definition, Pose::IDENTITY)
    }
}

/// One device definition placed once, keyed `head-test`.
fn design() -> (Document, RevisionId, SlotId, [PortId; 4]) {
    let ids = port_ids();
    let key = RevisionId::generate();
    let slot = SlotId::generate();
    let mut d = Document::new();
    doc::apply_all(
        &mut d,
        &[
            DocOp::Define {
                key,
                definition: definition(
                    "Head",
                    DefinitionKind::Device {
                        interface: head_interface(ids),
                    },
                ),
            },
            DocOp::Place {
                slot,
                placement: keyed(key, KEY),
            },
        ],
    )
    .expect("the keyed device is placed");
    (d, key, slot, ids)
}

fn apply(d: &mut Document, ops: Result<Vec<DocOp>, Error>) {
    let ops = ops.expect("the command answers ops");
    doc::apply_all(d, &ops).expect("the document takes them");
}

fn bound(ports: &[&str]) -> Bindings {
    let mut set = Bindings::new();
    for port in ports {
        set.apply(&Change::Define {
            occurrence: KEY.to_owned(),
            port: (*port).to_owned(),
        })
        .expect("a port is declared");
    }
    set
}

fn refused(result: Result<impl std::fmt::Debug, Error>) -> String {
    match result {
        Err(Error::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// A scene as stage 01 wrote it, in the writer's member order: no key, no device.
#[test]
fn a_scene_written_before_02_reads_and_writes_byte_for_byte() {
    let pose = json!({
        "cell": [0, 0, 0],
        "offset": ["0.5", "0.0", "0.0"],
        "typed": [null, null, null],
        "rotation": ["0.0", "0.0", "0.0", "1.0"],
        "scale": "1.0"
    });
    let old = json!({
        "schema": "ailuros.scene/1",
        "document": "11111111-0000-4000-8000-000000000001",
        "root": "11111111-0000-4000-8000-000000000002",
        "calibration": { "canvas": "0.01", "magnification": "1" },
        "definitions": [{
            "key": "11111111-0000-4000-8000-000000000003",
            "part": "11111111-0000-4000-8000-000000000004",
            "name": "Pod",
            "kind": { "part": {} },
            "source": null,
            "requires": [],
            "local_only": false,
            "slots": []
        }],
        "placements": [{
            "slot": "11111111-0000-4000-8000-000000000005",
            "definition": "11111111-0000-4000-8000-000000000003",
            "pose": pose,
            "parent": null,
            "record": null,
            "unit_metres": null,
            "overrides": [],
            "hidden": [],
            "installation": null,
            "earlier": [],
            "wear": [],
            "ratings": []
        }]
    });
    let mut text = serde_json::to_string_pretty(&old).expect("JSON");
    text.push('\n');

    let read = scene::read(text.as_bytes()).expect("a pre-02 scene reads");
    let placement = read.placements.values().next().expect("its placement");
    assert_eq!(placement.key, None, "an absent key reads as none");
    assert_eq!(
        String::from_utf8(scene::write(&read).expect("it writes")).expect("UTF-8"),
        text,
        "and writes back byte for byte"
    );
}

#[test]
fn a_device_and_a_key_travel_in_scene_json() {
    let (d, key, slot, ids) = design();
    let bytes = scene::write(&d).expect("version 1 carries a device and a key");
    let value: Value = serde_json::from_slice(&bytes).expect("JSON");
    assert_eq!(value["placements"][0]["slot"], slot.to_string());
    assert_eq!(value["placements"][0]["key"], KEY);
    let device = &value["definitions"][0]["kind"]["device"];
    assert_eq!(value["definitions"][0]["key"], key.to_string());
    assert_eq!(device["revision"], 1);
    let ports = device["ports"].as_array().expect("its ports");
    assert_eq!(ports.len(), 4);
    for (port, id) in ports.iter().zip(ids) {
        assert_eq!(port["id"], id.to_string());
    }
    assert_eq!(ports[0]["name"], "sense");
    assert_eq!(
        ports[0]["kind"],
        json!({ "terminal": { "domain": "electrical" } })
    );
    assert_eq!(ports[1]["kind"], json!({ "signal": { "direction": "output" } }));
    assert_eq!(
        ports[2]["kind"],
        json!({ "stream": { "direction": "output", "format": "lince.frame/1" } })
    );
    assert_eq!(ports[3]["kind"], json!({ "signal": { "direction": "input" } }));
    assert_eq!(ports[3]["signal"], "V");

    let read = scene::read(&bytes).expect("it reads back");
    assert_eq!(read, d, "the same design, key and interface included");
    assert_eq!(scene::write(&read).expect("it writes"), bytes);

    // Without its key the placement reads as unnamed; a port kind version 1 does not know and two
    // placements of one key are refused, never half read.
    let mut unnamed = value.clone();
    unnamed["placements"][0]
        .as_object_mut()
        .expect("an object")
        .remove("key");
    let read = scene::read(&serde_json::to_vec(&unnamed).expect("JSON")).expect("it reads");
    assert_eq!(read.placements[&slot].key, None);

    let mut unknown = value.clone();
    unknown["definitions"][0]["kind"]["device"]["ports"][0]["kind"] = json!({ "bus": {} });
    match scene::read(&serde_json::to_vec(&unknown).expect("JSON")) {
        Err(Error::Unsupported { reason, .. }) => {
            assert!(reason.contains("ports[0].kind"), "{reason}");
        }
        other => panic!("expected the unknown port kind refused, got {other:?}"),
    }

    let mut twice = value.clone();
    let mut second = value["placements"][0].clone();
    second["slot"] = Value::from(SlotId::generate().to_string());
    twice["placements"]
        .as_array_mut()
        .expect("placements")
        .push(second);
    assert!(
        matches!(
            scene::read(&serde_json::to_vec(&twice).expect("JSON")),
            Err(Error::Unsupported { .. })
        ),
        "one key names one placement"
    );
}

#[test]
fn a_key_names_one_placement_and_outlives_every_unit_fitted_there() {
    let (mut d, key, slot, ids) = design();
    let bindings = bound(&["sense"]);
    let sense = |d: &Document| {
        let resolved = endpoints::resolve(d, &bindings, Editors::default()).expect("it resolves");
        let one = resolved.get(KEY, "sense").expect("the bound terminal").clone();
        (one.slot, one.port_id, one.end)
    };
    let expected = (
        slot,
        ids[0],
        End {
            device: DeviceId(0),
            port: 0,
        },
    );
    assert_eq!(sense(&d), expected);

    // Fit a unit, fit another in its place, take it out: the key and the endpoint stay.
    let ops = units::fit(&d, slot, "SN-1", 10);
    apply(&mut d, ops);
    assert_eq!(sense(&d), expected);
    let ops = units::fit(&d, slot, "SN-2", 20);
    apply(&mut d, ops);
    assert_eq!(
        d.placements[&slot].installation.as_ref().map(|i| &*i.unit),
        Some("SN-2")
    );
    assert_eq!(sense(&d), expected);
    let ops = units::remove(&d, slot, 30);
    apply(&mut d, ops);
    assert_eq!(d.placements[&slot].installation, None);
    assert_eq!(d.placements[&slot].key.as_deref(), Some(KEY));
    assert_eq!(sense(&d), expected);

    // The key travels and reads back to the same endpoint.
    let reopened = scene::read(&scene::write(&d).expect("it writes")).expect("it reads");
    assert_eq!(sense(&reopened), expected);

    // A second placement cannot take the key, by the command or by the op.
    let other = SlotId::generate();
    doc::apply_all(
        &mut d,
        &[DocOp::Place {
            slot: other,
            placement: Placement::new(key, Pose::IDENTITY),
        }],
    )
    .expect("an unnamed placement");
    let why = refused(endpoints::name(&d, other, Some(KEY)));
    assert!(why.contains("already names"), "{why}");
    let take = DocOp::Key {
        slot: other,
        from: None,
        to: Some(Text::from(KEY)),
    };
    assert_eq!(
        doc::apply_all(&mut d, &[take]),
        Err((0, DocError::Exists(slot.pid())))
    );
    let copy = DocOp::Place {
        slot: SlotId::generate(),
        placement: keyed(key, KEY),
    };
    assert_eq!(
        doc::apply_all(&mut d, &[copy]),
        Err((0, DocError::Exists(slot.pid())))
    );

    // Naming it otherwise is one op, undone exactly; an unchanged key is no edit.
    let ops = endpoints::name(&d, other, Some("pod-2")).expect("a free key");
    let inverses = doc::apply_all(&mut d, &ops).expect("it applies");
    assert_eq!(d.placements[&other].key.as_deref(), Some("pod-2"));
    assert_eq!(doc::keyed(&d, "pod-2"), Some(other));
    doc::apply_all(&mut d, &inverses).expect("it undoes");
    assert_eq!(d.placements[&other].key, None);
    refused(endpoints::name(&d, slot, Some(KEY)));
}

#[test]
fn bindings_become_kernel_endpoints_and_are_refused_by_name() {
    let (mut d, _, slot, ids) = design();
    let resolved = endpoints::resolve(
        &d,
        &bound(&["frames", "presence", "sense", "setpoint"]),
        Editors::default(),
    )
    .expect("every binding resolves");

    let device = resolved.device(KEY).expect("the keyed device");
    assert_eq!((device.id, device.slot), (DeviceId(0), slot));
    assert_eq!(device.ports, ids.to_vec());
    let interface = &device.interface;
    assert_eq!(interface.name, KEY);
    assert_eq!(
        interface.port(0).map(|p| (&*p.name, &p.kind, p.direction)),
        Some((
            "sense",
            &kernel::Kind::Terminal(Domain::Electrical),
            kernel::Direction::Terminal
        ))
    );
    assert_eq!(
        interface.port(1).map(|p| (&*p.name, &p.kind, p.direction)),
        Some(("presence", &kernel::Kind::Signal(Data::Bool), kernel::Direction::Out))
    );
    assert_eq!(
        interface.port(2).map(|p| (&*p.name, &p.kind, p.direction)),
        Some((
            "frames",
            &kernel::Kind::Stream("lince.frame/1".to_owned()),
            kernel::Direction::Out
        ))
    );
    assert_eq!(
        interface.port(3).map(|p| (&*p.name, &p.kind, p.direction)),
        Some((
            "setpoint",
            &kernel::Kind::Signal(Data::real("V")),
            kernel::Direction::In
        ))
    );
    // Every input reaches every output at once: a zero-delay loop is refused, not missed.
    assert_eq!(interface.feedthrough, vec![(3, 1), (3, 2)]);

    for (number, (name, id)) in ["sense", "presence", "frames", "setpoint"]
        .into_iter()
        .zip(ids)
        .enumerate()
    {
        let one = resolved.get(KEY, name).expect("a bound terminal");
        assert_eq!(one.port_id, id, "{name}");
        assert_eq!(
            one.end,
            End {
                device: DeviceId(0),
                port: number as u16
            },
            "{name}"
        );
        assert_eq!(one.kernel.name, name);
        assert_eq!(one.sheet, Link::Unbound, "no sheet is named yet");
        assert_eq!(one.pads, Link::Unbound, "no board is named yet");
        assert_eq!(one.socket, None);
    }

    // A key no placement holds, a port the device does not have, and a keyed part with no typed
    // interface are each refused by name.
    let mut missing = Bindings::new();
    missing
        .apply(&Change::Define {
            occurrence: "head-spare".to_owned(),
            port: "sense".to_owned(),
        })
        .expect("declared");
    let why = refused(endpoints::resolve(&d, &missing, Editors::default()));
    assert!(why.contains("head-spare.sense") && why.contains("no placement"), "{why}");

    let why = refused(endpoints::resolve(&d, &bound(&["vbus"]), Editors::default()));
    assert!(why.contains("head-test.vbus") && why.contains("no port named"), "{why}");

    let plate = RevisionId::generate();
    doc::apply_all(
        &mut d,
        &[
            DocOp::Define {
                key: plate,
                definition: definition("Plate", DefinitionKind::Part),
            },
            DocOp::Place {
                slot: SlotId::generate(),
                placement: keyed(plate, "plate"),
            },
        ],
    )
    .expect("a keyed part");
    let mut on_part = Bindings::new();
    on_part
        .apply(&Change::Define {
            occurrence: "plate".to_owned(),
            port: "edge".to_owned(),
        })
        .expect("declared");
    let why = refused(endpoints::resolve(&d, &on_part, Editors::default()));
    assert!(why.contains("plate.edge") && why.contains("typed interface"), "{why}");

    // Two signals of one name cannot be told apart by a binding: the device is refused by key.
    let twin = port_ids();
    let mut doubled = Document::new();
    let dev = RevisionId::generate();
    doc::apply_all(
        &mut doubled,
        &[
            DocOp::Define {
                key: dev,
                definition: definition(
                    "Twin",
                    DefinitionKind::Device {
                        interface: Interface {
                            revision: 1,
                            ports: vec![
                                Port::directed(
                                    twin[0],
                                    Text::from("presence"),
                                    Direction::Output,
                                    Text::from("presence"),
                                ),
                                Port::directed(
                                    twin[1],
                                    Text::from("presence"),
                                    Direction::Output,
                                    Text::from("presence"),
                                ),
                            ],
                        },
                    },
                ),
            },
            DocOp::Place {
                slot: SlotId::generate(),
                placement: keyed(dev, "twin"),
            },
        ],
    )
    .expect("the scene allows two signals of one name");
    let why = refused(endpoints::devices(&doubled));
    assert!(why.contains("device twin"), "{why}");
}

const CARD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
);
/// The card's `assembly/bindings.json`: `head-test.sense` is J1 pin 2 on the root sheet, its pad 2
/// on the board, and `bench/contacts.csv` puts J1.2 in socket A2.
const ROOT: &str = "/9a510d2b-744a-40a6-aaeb-000000000001";
const J1: &str = "9a510d2b-744a-40a6-aaeb-000000000002";
const J1_FOOTPRINT: &str = "9a510d2b-744a-40a6-aaeb-000000000100";
const J1_PAD_2: &str = "9a510d2b-744a-40a6-aaeb-000000000111";

/// The Divider card with a device keyed `head-test` placed in its scene: the occurrence its
/// `assembly/bindings.json` names, with the one terminal port `sense`.
fn card_with_head() -> (Session, SlotId, PortId) {
    let mut archive = Archive::open_path(Path::new(CARD)).expect("the card opens");
    let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
    let device = RevisionId::generate();
    let slot = SlotId::generate();
    let sense = PortId::generate();
    let ops = vec![
        DocOp::Define {
            key: device,
            definition: definition(
                "Head test",
                DefinitionKind::Device {
                    interface: Interface {
                        revision: 1,
                        ports: vec![Port::terminal(
                            sense,
                            Text::from("sense"),
                            TerminalKind::Electrical,
                            Text::from("divided voltage"),
                        )],
                    },
                },
            ),
        },
        DocOp::Place {
            slot,
            placement: keyed(device, KEY),
        },
    ];
    let preview = session
        .preview(&Edit::Scene(ops))
        .expect("the keyed device previews");
    session.apply(preview).expect("it applies");
    (session, slot, sense)
}

#[test]
fn the_cards_binding_resolves_its_symbol_socket_and_pad() {
    let (session, slot, sense) = card_with_head();

    let resolved = session.endpoints().expect("the card's binding resolves");
    let one = resolved.get(KEY, "sense").expect("head-test.sense");
    assert_eq!((one.slot, one.port_id), (slot, sense));
    assert_eq!(
        one.end,
        End {
            device: DeviceId(0),
            port: 0
        }
    );
    let pin = one.sheet.found().expect("J1 pin 2 is on the sheet");
    assert_eq!(
        (&*pin.reference, &*pin.symbol_uuid, &*pin.pin),
        ("J1", J1, "2")
    );
    assert_eq!(one.socket.as_deref(), Some("A2"));
    assert_eq!(
        one.pads,
        Link::Found(BoardPads {
            board: "divider.kicad_pcb".to_owned(),
            footprint_uuid: J1_FOOTPRINT.to_owned(),
            pads: vec!["2".to_owned()],
        })
    );

    // A binding to a symbol the sheet no longer holds, or a pad its footprint lacks, is lost and
    // never moved to the reference's new symbol; a board the project lacks is lost too.
    let files: BTreeMap<String, Vec<u8>> = session
        .sources()
        .iter()
        .filter_map(|(path, staged)| {
            path.strip_prefix("electronics/")
                .map(|name| (name.to_owned(), staged.bytes.clone()))
        })
        .collect();
    let editors = Editors {
        electronics: Some(&files),
        contacts: None,
    };
    let mut stale = bound(&["sense"]);
    stale
        .apply(&Change::Bind {
            occurrence: KEY.to_owned(),
            port: "sense".to_owned(),
            to: Association::Sheet {
                sheet_path: ROOT.to_owned(),
                symbol_uuid: "9a510d2b-744a-40a6-aaeb-0000000009ff".to_owned(),
                pin: "2".to_owned(),
            },
        })
        .expect("bound");
    stale
        .apply(&Change::Bind {
            occurrence: KEY.to_owned(),
            port: "sense".to_owned(),
            to: Association::Layout {
                board: "divider.kicad_pcb".to_owned(),
                footprint_uuid: J1_FOOTPRINT.to_owned(),
                pad_uuids: vec!["9a510d2b-744a-40a6-aaeb-0000000009fe".to_owned()],
            },
        })
        .expect("bound");
    let resolved = endpoints::resolve(session.scene(), &stale, editors).expect("it resolves");
    let one = resolved.get(KEY, "sense").expect("head-test.sense");
    assert!(
        matches!(&one.sheet, Link::Lost(why) if why.contains("0000000009ff")),
        "{:?}",
        one.sheet
    );
    assert_eq!(one.socket, None, "no socket follows a lost symbol");
    assert!(
        matches!(&one.pads, Link::Lost(why) if why.contains("0000000009fe")),
        "{:?}",
        one.pads
    );

    let mut elsewhere = bound(&["sense"]);
    elsewhere
        .apply(&Change::Bind {
            occurrence: KEY.to_owned(),
            port: "sense".to_owned(),
            to: Association::Layout {
                board: "other.kicad_pcb".to_owned(),
                footprint_uuid: J1_FOOTPRINT.to_owned(),
                pad_uuids: vec![J1_PAD_2.to_owned()],
            },
        })
        .expect("bound");
    let resolved = endpoints::resolve(session.scene(), &elsewhere, editors).expect("resolves");
    assert!(
        matches!(
            &resolved.get(KEY, "sense").expect("bound").pads,
            Link::Lost(why) if why.contains("other.kicad_pcb")
        ),
        "a board the project lacks is lost"
    );
}

const SHEET: &str = "electronics/divider.kicad_sch";
/// The symbol drawn again where J1 stood, with a fresh identity.
const REDRAWN: &str = "9a510d2b-744a-40a6-aaeb-0000000009aa";

/// 02's contact followed through the editors: J1 renamed to J5 through the sheet editor, its
/// contact-table rows renamed in the same edit, saved and reopened, resolves to the same symbol,
/// pin, socket and pad; deleted and drawn again under the old label, it resolves to nothing and
/// requires explicit rebinding. The record is never rewritten.
#[test]
fn renaming_j1_keeps_the_contact_and_a_redrawn_j1_needs_explicit_rebinding() {
    let (mut session, slot, sense) = card_with_head();
    // The bench's writer is installed, as the editor installs it, so a renamed reference renames
    // its rows of `bench/contacts.csv` in the same edit.
    session.install_writer(
        lince_ailuros_project::objects::Discipline::Bench,
        lince_ailuros_project::bench::writer,
    );
    let binding = session
        .bytes_of(bindings::ONE_PATH)
        .expect("the card's binding")
        .to_vec();
    let at_start = session.endpoints().expect("it resolves");
    let start = at_start.get(KEY, "sense").expect("head-test.sense");
    let pads = start.pads.clone();
    assert!(matches!(pads, Link::Found(_)), "{pads:?}");
    assert_eq!(start.socket.as_deref(), Some("A2"));
    let contacts = |session: &Session| {
        lince_ailuros_project::bench::Contacts::read(
            session
                .bytes_of(lince_ailuros_project::bench::CONTACTS_PATH)
                .expect("the contact table"),
        )
        .expect("the contact table reads")
    };
    assert_eq!(contacts(&session).socket_of("J1", "2"), Some("A2"));

    // Rename J1 to J5 through the sheet editor: the Reference field and the instance's
    // reference together, each written once in the card's sheet, and J1's rows of the contact
    // table, as one edit.
    let text = String::from_utf8(session.bytes_of(SHEET).expect("the sheet").to_vec())
        .expect("UTF-8");
    let field = "(property \"Reference\" \"J1\"";
    let instance = "(reference \"J1\")";
    assert_eq!(
        (text.matches(field).count(), text.matches(instance).count()),
        (1, 1),
        "J1 is written once as a field and once as an instance"
    );
    let generation = session.generation();
    let preview = session
        .preview(&Edit::Sheet(SheetEdit {
            file: "divider.kicad_sch".to_owned(),
            target: Target::Symbol {
                uuid: J1.to_owned(),
            },
            change: SheetChange::RenameReference {
                reference: "J5".to_owned(),
            },
        }))
        .expect("the rename previews");
    let mut restaged = preview.sources.clone();
    restaged.sort();
    assert_eq!(
        restaged,
        vec![
            lince_ailuros_project::bench::CONTACTS_PATH.to_owned(),
            SHEET.to_owned()
        ],
        "the sheet and the contact table change together"
    );
    session.apply(preview).expect("it applies");
    assert_eq!(session.generation(), generation.next(), "one guarded edit");
    let text = String::from_utf8(session.bytes_of(SHEET).expect("the sheet").to_vec())
        .expect("UTF-8");
    assert_eq!(
        (
            text.matches("(property \"Reference\" \"J5\"").count(),
            text.matches("(reference \"J5\")").count(),
            text.matches(field).count() + text.matches(instance).count()
        ),
        (1, 1, 0),
        "J5 replaces both copies of J1, and no copy of J1 is left"
    );

    // Save and reopen.
    let scratch = tempdir().expect("a scratch directory");
    let destination = scratch.path().join("Divider.ailuros");
    session
        .save_revision(&destination, Expectation::absent())
        .expect("the save runs")
        .receipt()
        .expect("a receipt");
    drop(session);
    let mut archive = Archive::open_path(&destination).expect("the saved revision opens");
    let (mut reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");

    // The same contact: the same placement, port and kernel endpoint, the same symbol and pin
    // now read as J5, the same pad; and the record is the bytes it was.
    let after = reopened.endpoints().expect("it resolves after the reopen");
    let same = after.get(KEY, "sense").expect("head-test.sense");
    assert_eq!((same.slot, same.port_id, same.end), (slot, sense, start.end));
    let pin = same.sheet.found().expect("the renamed symbol is the bound one");
    assert_eq!(
        (&*pin.reference, &*pin.symbol_uuid, &*pin.pin),
        ("J5", J1, "2")
    );
    assert_eq!(same.pads, pads);
    assert_eq!(same.socket.as_deref(), Some("A2"), "the same socket, read under J5");
    let table = contacts(&reopened);
    assert_eq!(table.socket_of("J5", "2"), Some("A2"));
    assert_eq!(table.socket_of("J1", "2"), None, "no row is left under the old label");
    assert_eq!(
        reopened.bytes_of(bindings::ONE_PATH),
        Some(binding.as_slice())
    );

    // Delete the symbol and draw a new one where it stood, under the old label J1.
    let remove = reopened
        .preview(&Edit::Sheet(SheetEdit {
            file: "divider.kicad_sch".to_owned(),
            target: Target::Symbol {
                uuid: J1.to_owned(),
            },
            change: SheetChange::RemoveSymbol,
        }))
        .expect("the removal previews");
    reopened.apply(remove).expect("the symbol is deleted");
    let draw = reopened
        .preview(&Edit::Sheet(SheetEdit {
            file: "divider.kicad_sch".to_owned(),
            target: Target::Root,
            change: SheetChange::AddSymbol {
                lib_id: "Ailuros:J1_Test".to_owned(),
                footprint: None,
                reference: "J1".to_owned(),
                value: "J1_Test".to_owned(),
                at: [30_480_000, 50_800_000],
                rotation_mdeg: 0,
                unit: 1,
                uuid: REDRAWN.to_owned(),
            },
        }))
        .expect("the new J1 previews");
    reopened.apply(draw).expect("the new J1 is drawn");

    // The label is J1 again, and nothing follows it: the contact is lost by name, no socket is
    // read for it, and the record still names the deleted symbol, unchanged.
    let redrawn = reopened.endpoints().expect("it resolves");
    let lost = redrawn.get(KEY, "sense").expect("head-test.sense");
    let named = |why: &str| why.contains(J1) && why.contains("bound explicitly");
    assert!(
        matches!(&lost.sheet, Link::Lost(why) if named(why)),
        "{:?}",
        lost.sheet
    );
    assert_eq!(lost.socket, None);
    assert_eq!(
        reopened.bytes_of(bindings::ONE_PATH),
        Some(binding.as_slice()),
        "drawing a symbol rewrites no binding"
    );
    let set = bindings::of_project(reopened.sources()).expect("the records");
    match set.recreated(REDRAWN) {
        Requirement::ExplicitRebinding { symbol_uuid, .. } => assert_eq!(symbol_uuid, REDRAWN),
        other => panic!("expected explicit rebinding, found {other:?}"),
    }
    assert_eq!(
        set.recreated(J1),
        Requirement::Resolved {
            occurrence: KEY.to_owned(),
            port: "sense".to_owned(),
        },
        "the record still names the symbol that was deleted"
    );
}
