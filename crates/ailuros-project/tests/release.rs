//! `workshop_delivery`: one coherent manufacturing handoff, or none.
//!
//! The fixture is the `card-2` divider of stage 19. Its exported delivery must read back **three
//! placements, three plated component holes, one via and three connected groups** — four plated
//! holes in two groups, three plated at 1.0 mm and one via at 0.4 mm — with the placements at
//! `J1 (10, -5) F.Cu`, `R1 (21, -5) B.Cu` and `R2 (30, -7.54) B.Cu` in the export frame, and the
//! groups `VIN {J1.1, R1.1}`, `SENSE {J1.2, R1.2, R2.1}` and `RET {J1.3, R2.2}`.
//!
//! The export reverses y relative to the board frame of stage 11, so every comparison happens in
//! one frame and no raw angle is ever compared. Two deliberate faults must fail **even when those
//! summaries still match**: R1 reflected across the horizontal axis through its unchanged origin,
//! and a copper path broken without changing its net attributes.
//!
//! **There is no `lince_store` import anywhere in this file, and none in `release.rs`.** That is
//! the assertion that planning stays out of stock postings: the module holds no inventory handle by
//! construction, so a preview, a plan and a simulation cannot move stock even by mistake.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::path::PackagePath;
use lince_ailuros_package::{Inventory, Item};

use lince_ailuros_project::dependencies::{Decision, Obligation, ObligationKind, Review};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef, Quantity};
use lince_ailuros_project::release::{
    Accepted, Basis, Blocking, DIRECTORY, Delivery, DeliveryKind, Drill, Exception, Firmware,
    Frame, Geometry,
    InspectionStep, Installation, Ipc2581, LineItem, Movement, PadCentre, PlacementCheck, Produced,
    ReadbackResult, Reader, Sensitive, Side, SourceCheck, ToleranceNote, UnitChange,
    check_readback, confirmed, digest, leaked_path, read_back, resolve_quantities, restore,
    unresolved_occurrences,
};
use lince_ailuros_project::{Error, ProjectId, RevisionId};

/// The units, origin and process every synthetic output here is produced under.
fn basis() -> Basis {
    Basis::new(
        "mm",
        "the board's source origin, top view, y up",
        "two-layer FR-4 board from the project's stack",
    )
}

fn project() -> ProjectId {
    ProjectId("head".to_owned())
}

fn revision() -> RevisionId {
    RevisionId("card-2".to_owned())
}

fn path(text: &str) -> PackagePath {
    PackagePath::new(text).expect("a package-relative path")
}

fn source(text: &str) -> ObjectRef {
    ObjectRef::source(&project(), text).expect("a source reference under a version 1 directory")
}

/// One footprint placement and one of its pads: the board-side identity of an occurrence.
fn occurrence(footprint: &str) -> ObjectRef {
    ObjectRef::new(
        project(),
        Vec::new(),
        Discipline::Electronics,
        ObjectKey::BoardPad {
            board: "divider.kicad_pcb".to_owned(),
            footprint: footprint.to_owned(),
            pad: "1".to_owned(),
        },
    )
    .expect("a board pad reference")
}

fn centre(x_mm: f64, y_mm: f64, side: Side) -> PadCentre {
    PadCentre { x_mm, y_mm, side }
}

/// A plated hole crossing the whole stack.
fn drill(diameter_mm: f64) -> Drill {
    Drill {
        from_layer: Side::Top.layer().to_owned(),
        to_layer: Side::Bottom.layer().to_owned(),
        diameter_mm,
        plated: true,
    }
}

/// The accepted layout, in the board frame of stage 11.
///
/// The three connector pins sit on a 2.54 mm pitch from the J1 origin; each resistor's two lands
/// sit 0.8 mm either side of its own origin along x.
fn accepted_geometry() -> Geometry {
    Geometry {
        frame: Frame::Board,
        islands: BTreeSet::from([
            Geometry::island(&["J1.1", "R1.1"]),
            Geometry::island(&["J1.2", "R1.2", "R2.1"]),
            Geometry::island(&["J1.3", "R2.2"]),
        ]),
        // The card's pads as 11-boards.lingua states them: J1 through the board, mounted on the
        // front; both resistors on the back.
        pads: BTreeMap::from([
            ("J1.1".to_owned(), centre(10.0, 5.0, Side::Top)),
            ("J1.2".to_owned(), centre(10.0, 7.54, Side::Top)),
            ("J1.3".to_owned(), centre(10.0, 10.08, Side::Top)),
            ("R1.1".to_owned(), centre(21.0, 5.0, Side::Bottom)),
            ("R1.2".to_owned(), centre(21.0, 7.54, Side::Bottom)),
            ("R2.1".to_owned(), centre(30.0, 7.54, Side::Bottom)),
            ("R2.2".to_owned(), centre(30.0, 10.08, Side::Bottom)),
        ]),
        // Three plated component holes at 1.0 mm and one via at 0.4 mm: four holes in two groups.
        drills: vec![drill(1.0), drill(1.0), drill(1.0), drill(0.4)],
    }
}

/// The same layout as the manufacturing export writes it: y runs the other way.
fn exported_geometry() -> Geometry {
    let accepted = accepted_geometry();
    Geometry {
        frame: Frame::Export,
        islands: accepted.islands.clone(),
        pads: accepted
            .pads
            .iter()
            .map(|(name, pad)| (name.clone(), centre(pad.x_mm, -pad.y_mm, pad.side)))
            .collect(),
        drills: accepted.drills.clone(),
    }
}

/// What the accepted layout must read back.
fn accepted_readback() -> ReadbackResult {
    ReadbackResult {
        placements: 3,
        component_holes: 3,
        vias: 1,
        groups: 3,
        geometry: accepted_geometry(),
        mismatches: Vec::new(),
    }
}

/// What the independent reader actually reconstructed from the delivery.
fn observed_readback() -> ReadbackResult {
    ReadbackResult {
        geometry: exported_geometry(),
        ..accepted_readback()
    }
}

/// The parts list, resolved from the four board positions. `R3` is an unpopulated position.
fn parts() -> Vec<LineItem> {
    let catalogue: BTreeMap<&str, &str> = BTreeMap::from([
        ("J1", "CONN-3POS-2.54"),
        ("R1", "R-0805-10k"),
        ("R2", "R-0805-10k"),
    ]);
    let of = move |object: &ObjectRef| -> Option<String> {
        match &object.key {
            ObjectKey::BoardPad { footprint, .. } => catalogue
                .get(footprint.as_str())
                .map(|part| (*part).to_owned()),
            _ => None,
        }
    };
    resolve_quantities(&positions(), &of)
}

/// The four board positions, in the order the layout lists them.
fn positions() -> Vec<ObjectRef> {
    ["J1", "R1", "R2", "R3"]
        .into_iter()
        .map(occurrence)
        .collect()
}

/// The accepted delivery of the `card-2` board.
fn delivery() -> Delivery {
    let at = revision();
    let mut delivery = Delivery::new(&at, DeliveryKind::Board);
    delivery.files.insert(
        path("release/divider.xml"),
        Produced::new(
            b"<IPC-2581 revision=\"C\"/>".to_vec(),
            vec![
                source("electronics/divider.kicad_pcb"),
                source("electronics/divider.kicad_sch"),
            ],
            "kicad-cli 10.0 pcb export ipc2581 --version C --units mm",
            &at,
        ).based_on(basis()),
    );
    delivery.parts = parts();
    delivery.placements = vec![
        PlacementCheck {
            reference: "J1".to_owned(),
            side: Side::Top,
            mirrored: false,
        },
        PlacementCheck {
            reference: "R1".to_owned(),
            side: Side::Bottom,
            mirrored: false,
        },
        PlacementCheck {
            reference: "R2".to_owned(),
            side: Side::Bottom,
            mirrored: false,
        },
    ];
    delivery.sources = vec![SourceCheck {
        path: path("electronics/divider.kicad_pcb"),
        inspected: digest(b"the inspected board"),
        found: digest(b"the inspected board"),
    }];
    delivery.inspection = vec![InspectionStep {
        id: "continuity".to_owned(),
        what: "every intended group is continuous and no other pair is joined".to_owned(),
        method: "four-wire continuity against the inspection plan".to_owned(),
        acceptance: "all three groups continuous, zero unintended joins".to_owned(),
        evidence: Some(source("evidence/continuity.json")),
    }];
    delivery.readback = Some(observed_readback());
    delivery
}

/// Two accepted deliveries, the later of which `restore` must return.
fn history() -> Vec<Accepted> {
    vec![
        Accepted {
            revision: revision(),
            digest: digest(b"the first accepted delivery"),
            at: "2026-11-02T09:00:00Z".to_owned(),
        },
        Accepted {
            revision: revision(),
            digest: digest(b"the last accepted delivery"),
            at: "2026-12-01T14:30:00Z".to_owned(),
        },
    ]
}

/// Every count the readback declares, for the assertions that must stay matched.
fn summaries(result: &ReadbackResult) -> (usize, usize, usize, usize) {
    (
        result.placements,
        result.component_holes,
        result.vias,
        result.groups,
    )
}

/// The accepted `card-2` delivery as it is actually produced: the IPC-2581 revision C bytes
/// `lince-ecad` exports for the accepted card, read back by the independent reader from those
/// exact bytes and nothing else.
fn exported_delivery() -> (Delivery, Vec<u8>) {
    let board = lince_ecad::prototype::divider_board().expect("the accepted card");
    let xml = lince_ecad::fabrication::export_ipc2581(
        &board,
        board.revision(),
        &lince_ecad::routing::Layers::two_sided(),
    )
    .expect("the IPC-2581C delivery is exported");
    let bytes = xml.into_bytes();
    let at = revision();
    let mut delivery = delivery();
    delivery.files.insert(
        path("release/divider.xml"),
        Produced::new(
            bytes.clone(),
            vec![
                source("electronics/divider.kicad_pcb"),
                source("electronics/divider.kicad_sch"),
            ],
            "lince-ecad fabrication::export_ipc2581 revision C, mm",
            &at,
        ).based_on(basis()),
    );
    delivery.readback = Some(
        read_back(Some(&Ipc2581::two_sided()), &bytes)
            .expect("the independent reader reconstructs the exported bytes"),
    );
    (delivery, bytes)
}

#[test]
fn workshop_delivery() {
    let (delivery, bytes) = exported_delivery();
    let shipped = &delivery.files[&path("release/divider.xml")];
    assert_eq!(
        digest(&bytes),
        digest(&shipped.bytes),
        "the readback read the shipped bytes"
    );
    let observed = delivery.readback.clone().expect("an independent readback");
    assert_eq!(
        observed.geometry.frame,
        Frame::Export,
        "the delivery's own frame is declared"
    );
    assert!(observed.mismatches.is_empty(), "{:?}", observed.mismatches);

    // The exact counts the Record requires.
    assert_eq!(observed.placements, 3);
    assert_eq!(observed.component_holes, 3);
    assert_eq!(observed.vias, 1);
    assert_eq!(observed.groups, 3);
    // Four plated holes in two groups: three component holes at 1.0 mm and one via at 0.4 mm.
    assert_eq!(observed.plated_holes(), 4);
    assert_eq!(observed.geometry.drills.len(), 4);
    assert_eq!(
        observed
            .geometry
            .drills
            .iter()
            .filter(|drill| (drill.diameter_mm - 1.0).abs() < 1e-9)
            .count(),
        3
    );
    assert_eq!(
        observed
            .geometry
            .drills
            .iter()
            .filter(|drill| (drill.diameter_mm - 0.4).abs() < 1e-9)
            .count(),
        1
    );
    // Three connected groups, reconstructed from copper and not from net attributes.
    assert_eq!(observed.geometry.islands.len(), 3);
    assert!(
        observed
            .geometry
            .islands
            .contains(&Geometry::island(&["J1.2", "R1.2", "R2.1"]))
    );
    // Seven electrical terminals across the three groups.
    assert_eq!(
        observed
            .geometry
            .islands
            .iter()
            .map(|island| island.len())
            .sum::<usize>(),
        7
    );

    // Read back in one frame, the accepted layout and the delivery agree exactly.
    let findings = check_readback(&accepted_readback(), &observed);
    assert!(
        findings.is_empty(),
        "{findings:?}\nread back: {:?}",
        observed.geometry
    );

    let review = Review::new();
    assert!(delivery.blocks(&revision(), &review).is_empty());
    assert!(delivery.publishable(&revision(), &review));
}

#[test]
fn the_reconstruction_is_delegated_to_the_independent_reader() {
    // An unperformed readback is a missing capability, never a passing one.
    match read_back(None, b"<IPC-2581/>") {
        Err(Error::Unavailable { capability, .. }) => {
            assert_eq!(capability, "job.fabrication-readback");
        }
        other => panic!("no reader is a missing capability, got {other:?}"),
    }

    // The shipped reader is the one in `lince_ecad::fabrication_review`, which owns the bounded XML
    // parsing and the reconstruction of copper, pad centres, faces and drill spans. A document that
    // is not an IPC-2581 revision C delivery is refused by it, not by this crate.
    let reader = Ipc2581::two_sided();
    assert_eq!(reader.copper_layers, 2);
    assert!(reader.reconstruct(b"<something-else/>").is_err());
}

#[test]
fn both_faces_report_one_plated_contact_once() {
    // A plated hole shows the same contact on both faces; each component pin is counted once per
    // net, so the island has two members and not three.
    let island = Geometry::island(&["J1.1", "R1.1", "J1.1"]);
    assert_eq!(island.len(), 2);
}

#[test]
fn positions_are_compared_in_one_frame() {
    // Declared as an export, the reversed y is brought back to the board frame and agrees.
    assert!(check_readback(&accepted_readback(), &observed_readback()).is_empty());

    // Declared as the board frame, the same numbers are a displacement of every pad off the axis.
    let mislabelled = ReadbackResult {
        geometry: Geometry {
            frame: Frame::Board,
            ..exported_geometry()
        },
        ..accepted_readback()
    };
    let findings = check_readback(&accepted_readback(), &mislabelled);
    assert_eq!(
        findings
            .iter()
            .filter(|finding| finding.id == "workshop_delivery.pad-centre.failed")
            .count(),
        7,
        "every pad is off its accepted centre: {findings:?}"
    );
}

#[test]
fn a_mirrored_bottom_placement_blocks_publication() {
    let mut delivery = delivery();
    delivery.placements[1].mirrored = true;

    // Reflecting R1 across the vertical axis through its unchanged origin leaves the origin, the
    // counts and the net attributes exactly as they were: its two lands sit on that axis, along
    // y, so they do not move. What changes is which face carries them.
    let mut geometry = exported_geometry();
    for name in ["R1.1", "R1.2"] {
        let pad = geometry.pads.get_mut(name).expect("a reflected land");
        pad.side = Side::Top;
    }
    let reflected = ReadbackResult {
        geometry,
        ..accepted_readback()
    };
    assert_eq!(
        summaries(&reflected),
        summaries(&accepted_readback()),
        "the script's summaries still match"
    );
    let findings = check_readback(&accepted_readback(), &reflected);
    assert_eq!(
        findings
            .iter()
            .filter(|finding| finding.id == "workshop_delivery.face.failed")
            .count(),
        2,
        "a reversed footprint must fail: {findings:?}"
    );
    delivery.readback = Some(reflected);

    let review = Review::new();
    assert_eq!(
        delivery.blocks(&revision(), &review),
        vec![Blocking::MirroredPlacement {
            reference: "R1".to_owned(),
            side: "bottom",
        }]
    );
    assert!(!delivery.publishable(&revision(), &review));

    // Editing stays available and the last accepted delivery is still there.
    assert!(delivery.stage().is_ok());
    let history = history();
    let accepted = restore(&history, &revision()).expect("the last accepted delivery");
    assert_eq!(accepted.digest, digest(b"the last accepted delivery"));
}

#[test]
fn a_broken_copper_path_blocks_publication_even_when_the_summaries_match() {
    // The SENSE path is cut between R1.2 and R2.1 without touching a single net attribute, so the
    // delivery still declares three connected groups while its copper reconstructs into four
    // islands. Net assignments alone cannot prove physical continuity.
    let mut geometry = exported_geometry();
    geometry.islands = BTreeSet::from([
        Geometry::island(&["J1.1", "R1.1"]),
        Geometry::island(&["J1.2", "R1.2"]),
        Geometry::island(&["R2.1"]),
        Geometry::island(&["J1.3", "R2.2"]),
    ]);
    let broken = ReadbackResult {
        geometry,
        ..accepted_readback()
    };
    assert_eq!(
        summaries(&broken),
        summaries(&accepted_readback()),
        "the script's summaries still match"
    );

    let findings = check_readback(&accepted_readback(), &broken);
    assert!(
        findings
            .iter()
            .any(|finding| finding.id == "workshop_delivery.continuity.failed"),
        "a declared group count that disagrees with the copper is itself a finding: {findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.id == "workshop_delivery.islands.failed"),
        "{findings:?}"
    );

    // The project is still editable and the last accepted delivery is still restorable.
    let mut delivery = delivery();
    delivery.readback = Some(broken);
    assert!(delivery.stage().is_ok());
    assert!(restore(&history(), &revision()).is_some());
}

#[test]
fn a_missing_review_blocks_publication() {
    let at = revision();
    let mut delivery = delivery();
    delivery.files.insert(
        path("release/stack.json"),
        Produced::new(
            b"{\"layers\":2}".to_vec(),
            vec![source("electronics/divider.kicad_pcb")],
            "lince-ecad 1 export_stack",
            &at,
        ).based_on(basis())
        .depending_on(&["supplier-footprints"]),
    );

    // Nothing in the review mentions the supplier collection at all.
    let review = Review::new();
    assert_eq!(
        delivery.blocks(&at, &review),
        vec![Blocking::MissingReview {
            item: "supplier-footprints".to_owned(),
        }]
    );
    assert!(!delivery.publishable(&at, &review));

    // Editing stays available and the last accepted delivery is still there.
    assert!(delivery.stage().is_ok());
    assert!(restore(&history(), &at).is_some());

    // Once the item is declared, the delivery is publishable again.
    let declared = Review::from_inventory(&Inventory::new(vec![library(
        "supplier-footprints",
        "CC-BY-SA-4.0",
        "permitted",
    )]));
    assert!(
        !delivery
            .blocks(&at, &declared)
            .iter()
            .any(|blocking| matches!(blocking, Blocking::MissingReview { .. }))
    );
}

#[test]
fn a_changed_source_blocks_publication() {
    let mut delivery = delivery();
    delivery.sources[0].found = digest(b"the board as it is now");
    assert_eq!(delivery.changed_sources().len(), 1);

    let review = Review::new();
    assert_eq!(
        delivery.blocks(&revision(), &review),
        vec![Blocking::ChangedSource {
            path: "electronics/divider.kicad_pcb".to_owned(),
            inspected: digest(b"the inspected board"),
            found: digest(b"the board as it is now"),
        }]
    );
    assert!(!delivery.publishable(&revision(), &review));

    // Editing stays available and the last accepted delivery is still there.
    assert!(delivery.stage().is_ok());
    assert!(restore(&history(), &revision()).is_some());
}

#[test]
fn quantities_resolve_from_occurrences() {
    let parts = parts();
    // Two BOM groups with quantities 1 and 2, exactly as the export declares.
    assert_eq!(parts.len(), 2);
    let mut quantities: Vec<u32> = parts.iter().map(|item| item.quantity).collect();
    quantities.sort_unstable();
    assert_eq!(quantities, vec![1, 2]);

    let resistors = parts
        .iter()
        .find(|item| item.reference == "R-0805-10k")
        .expect("the resistor line");
    // Two occurrences of one part give quantity 2 with both occurrences retained.
    assert_eq!(resistors.quantity, 2);
    assert_eq!(resistors.from.len(), 2);
    assert!(resistors.from.contains(&occurrence("R1")));
    assert!(resistors.from.contains(&occurrence("R2")));

    let connector = parts
        .iter()
        .find(|item| item.reference == "CONN-3POS-2.54")
        .expect("the connector line");
    assert_eq!(connector.quantity, 1);
    assert_eq!(connector.from, vec![occurrence("J1")]);

    // There is no API for a hand-typed quantity: every count is the size of its occurrence group.
    for item in &parts {
        assert_eq!(item.quantity as usize, item.from.len());
    }

    // An unpopulated position stays visible instead of being folded into a neighbouring line.
    let unpopulated =
        unresolved_occurrences(&positions(), &|object: &ObjectRef| match &object.key {
            ObjectKey::BoardPad { footprint, .. } if footprint == "R3" => None,
            ObjectKey::BoardPad { .. } => Some("a part".to_owned()),
            _ => None,
        });
    assert_eq!(unpopulated, vec![occurrence("R3")]);
}

#[test]
fn staging_refuses_a_foreign_revision() {
    let mut delivery = delivery();
    let earlier = RevisionId("bench-1".to_owned());
    delivery.files.insert(
        path("release/stack.json"),
        Produced::new(
            b"{\"layers\":2}".to_vec(),
            vec![source("electronics/divider.kicad_pcb")],
            "lince-ecad 1 export_stack",
            &earlier,
        ).based_on(basis()),
    );

    match delivery.stage() {
        Err(Error::Refused(reason)) => {
            assert!(reason.contains("release/stack.json"), "{reason}");
            assert!(reason.contains("bench-1"), "{reason}");
            assert!(reason.contains("one inspected revision"), "{reason}");
        }
        other => panic!("one delivery belongs to one revision, got {other:?}"),
    }

    // The same fault is reported as a block, which leaves the project editable.
    assert!(
        delivery
            .blocks(&revision(), &Review::new())
            .contains(&Blocking::ForeignRevision {
                path: "release/stack.json".to_owned(),
                revision: earlier,
            })
    );
}

#[test]
fn every_staged_entry_is_derived_with_its_inputs_and_producer() {
    let staged = delivery().stage().expect("one coherent set");
    assert_eq!(staged.len(), 1);
    for (staged_at, member) in &staged {
        assert!(staged_at.as_str().starts_with(DIRECTORY), "{staged_at}");
        assert_eq!(member.role, Role::Derived);
        let inputs = member
            .inputs
            .as_ref()
            .expect("a derived member names its inputs");
        assert!(!inputs.is_empty());
        assert!(inputs.contains(&path("electronics/divider.kicad_pcb")));
        let producer = member
            .producer
            .as_ref()
            .expect("a derived member names its producing tool");
        assert!(producer.contains("ipc2581"), "{producer}");
    }
}

/// One library collection in the dependency inventory.
fn library(id: &str, license: &str, redistribution: &str) -> Item {
    Item {
        affects: vec!["open the board footprints".to_owned()],
        alternative: Some("draw the footprints in the project's own library".to_owned()),
        digest_scope: None,
        id: id.to_owned(),
        included: true,
        kind: "library-collection".to_owned(),
        license: license.to_owned(),
        origin: "the project's local libraries".to_owned(),
        reason: Some("reviewed for this revision".to_owned()),
        redistribution: redistribution.to_owned(),
        revision: "1".to_owned(),
        sha256: None,
        source: "available".to_owned(),
    }
}

#[test]
fn a_shared_copy_excludes_a_restricted_payload_and_refuses_a_local_path() {
    let at = revision();
    let mut delivery = delivery();
    // A stack built from a collection whose terms are unresolved.
    delivery.files.insert(
        path("release/stack.json"),
        Produced::new(
            b"{\"layers\":2}".to_vec(),
            vec![source("electronics/divider.kicad_pcb")],
            "lince-ecad 1 export_stack",
            &at,
        ).based_on(basis())
        .depending_on(&["supplier-footprints"]),
    );
    // Derived data that read that stack, which a recipient must review.
    delivery.files.insert(
        path("release/assembly.csv"),
        Produced::new(
            b"ref,side\nJ1,F.Cu\n".to_vec(),
            vec![
                source("release/stack.json"),
                source("electronics/divider.kicad_pcb"),
            ],
            "lince-ecad 1 placement",
            &at,
        ).based_on(basis()),
    );
    // Provisioning state, which stage 19 excludes outright.
    delivery.files.insert(
        path("release/provisioning.json"),
        Produced::new(
            b"{\"serial\":\"0001\"}".to_vec(),
            vec![source("firmware/head/Cargo.toml")],
            "lince-worker 1 provision",
            &at,
        ).based_on(basis())
        .restricted(Sensitive::ProvisioningState),
    );
    // A path carrying a home reference, which never travels at all.
    delivery.files.insert(
        path("release/~/divider.xml"),
        Produced::new(
            b"<IPC-2581 revision=\"C\"/>".to_vec(),
            vec![source("electronics/divider.kicad_pcb")],
            "kicad-cli 10.0",
            &at,
        ).based_on(basis()),
    );

    let mut review = Review::from_inventory(&Inventory::new(vec![
        library("supplier-footprints", "unknown", "unverified"),
        library("kicad-library", "CC-BY-SA-4.0", "permitted"),
    ]));
    review
        .record_for(Decision {
            item: "kicad-library".to_owned(),
            obligations: vec![Obligation::new(
                ObligationKind::RetainNotice,
                &["electronics/parts/"],
                "keep the library notice with the copied footprints",
            )],
            accepted: true,
            recorded_by: "the builder".to_owned(),
            evidence: Vec::new(),
        }, lince_ailuros_project::dependencies::Permissions {
            manufacture: true, ..Default::default()
        })
        .expect("a decision with an author and a package-relative obligation");

    let shared = delivery.shareable(&review);

    // The restricted payload is excluded with its reason.
    let (excluded, reason) = shared
        .excluded
        .iter()
        .find(|(path, _)| path.as_str() == "release/stack.json")
        .expect("the restricted payload is excluded");
    assert_eq!(excluded.as_str(), "release/stack.json");
    assert!(reason.contains("supplier-footprints"), "{reason}");

    // Provisioning state never travels.
    assert!(shared.excluded.iter().any(|(path, reason)| path.as_str()
        == "release/provisioning.json"
        && reason.contains("provisioning state")));

    // The derived data that depended on the excluded stack is marked for review.
    assert_eq!(shared.needs_review, vec![path("release/assembly.csv")]);
    assert!(!shared.included.contains(&path("release/assembly.csv")));

    // The required notice travels with what does ship.
    assert_eq!(shared.notices.len(), 1);
    assert_eq!(shared.notices[0].kind, ObligationKind::RetainNotice);

    // An entry whose path carries a local reference is refused outright, naming what leaked.
    assert!(
        shared
            .refused
            .iter()
            .any(|refusal| refusal.contains("release/~/divider.xml") && refusal.contains('~')),
        "{:?}",
        shared.refused
    );
    assert!(!shared.included.contains(&path("release/~/divider.xml")));
    assert!(shared.included.contains(&path("release/divider.xml")));

    // A notice carrying an absolute path cannot reach the review in the first place, and
    // `shareable` checks again on the way out.
    assert!(leaked_path("keep the notice in /home/user/notes.txt").is_some());
    assert!(
        review
            .record(Decision {
                item: "kicad-library".to_owned(),
                obligations: vec![Obligation::new(
                    ObligationKind::Attribution,
                    &["electronics/parts/"],
                    "credit the origin as recorded in /home/user/terms.txt",
                )],
                accepted: true,
                recorded_by: "the builder".to_owned(),
                evidence: Vec::new(),
            })
            .is_err()
    );
}

#[test]
fn a_programmed_unit_without_an_installation_record_is_blocked() {
    let at = revision();
    let mut delivery = delivery();
    delivery.kind = DeliveryKind::ProgrammedUnit;

    // No firmware at all: the image identity and its target are missing.
    assert!(
        delivery
            .blocks(&at, &Review::new())
            .contains(&Blocking::MissingCheck {
                id: "release.firmware-artifact".to_owned(),
                what:
                    "a programmed unit carries the image identity and the target it was built for"
                        .to_owned(),
            })
    );

    // The image is identified but nothing records that it was written to a unit.
    delivery.firmware = Some(Firmware {
        artifact: source("firmware/head/image.bin"),
        target: "riscv32imac-unknown-none-elf".to_owned(),
        sha256: digest(b"the built image"),
        installed: None,
    });
    let blocked = delivery.blocks(&at, &Review::new());
    assert!(
        blocked.iter().any(|blocking| matches!(
            blocking,
            Blocking::MissingCheck { id, what }
                if id == "release.installation-record"
                    && what.contains("riscv32imac-unknown-none-elf")
        )),
        "{blocked:?}"
    );
    assert!(!delivery.publishable(&at, &Review::new()));

    // With the installation recorded, the programmed unit is publishable.
    if let Some(firmware) = delivery.firmware.as_mut() {
        firmware.installed = Some(Installation {
            unit: ObjectRef::new(
                project(),
                Vec::new(),
                Discipline::Assembly,
                ObjectKey::Unit {
                    serial: "head-0001".to_owned(),
                },
            )
            .expect("a serialized physical unit"),
            at: "2026-12-05T11:00:00Z".to_owned(),
            by: "the builder".to_owned(),
        });
    }
    assert!(delivery.publishable(&at, &Review::new()));
}

#[test]
fn a_substitution_produces_a_new_release_and_an_exchange_does_not() {
    let at = revision();

    let mut substituted = delivery();
    substituted.changes = vec![UnitChange::Substitution {
        reference: "R2".to_owned(),
        from: occurrence("R2"),
        to: occurrence("R2b"),
    }];
    let blocked = substituted.blocks(&at, &Review::new());
    assert!(
        blocked.iter().any(|blocking| matches!(
            blocking,
            Blocking::Substitution { reference, .. } if reference == "R2"
        )),
        "{blocked:?}"
    );

    // Exchanging two approved units of the same revision updates the installation history and
    // leaves the release standing.
    let mut exchanged = delivery();
    exchanged.changes = vec![UnitChange::Exchange {
        reference: "the head position".to_owned(),
        removed: ObjectRef::new(
            project(),
            Vec::new(),
            Discipline::Assembly,
            ObjectKey::Unit {
                serial: "head-0001".to_owned(),
            },
        )
        .expect("the unit taken out"),
        installed: ObjectRef::new(
            project(),
            Vec::new(),
            Discipline::Assembly,
            ObjectKey::Unit {
                serial: "head-0002".to_owned(),
            },
        )
        .expect("the unit put in"),
        revision: at.clone(),
    }];
    assert!(exchanged.publishable(&at, &Review::new()));
    assert_eq!(exchanged.exchanges().len(), 1);
}

#[test]
fn planning_stays_out_of_stock_postings() {
    let delivery = delivery();
    let planned = delivery.planned();
    // Intent only: two lines, one of quantity 1 and one of quantity 2. Nothing is posted.
    assert_eq!(planned.len(), 2);
    let mut quantities: Vec<u32> = planned.iter().map(|one| one.quantity).collect();
    quantities.sort_unstable();
    assert_eq!(quantities, vec![1, 2]);

    // Only a confirmed movement may be posted by the caller.
    let movements = vec![
        Movement {
            part: occurrence("R1"),
            quantity: -2,
            confirmed: true,
        },
        Movement {
            part: occurrence("J1"),
            quantity: -1,
            confirmed: false,
        },
    ];
    let posted = confirmed(&movements);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].quantity, -2);
    assert!(posted.iter().all(|movement| movement.confirmed));
}

#[test]
fn restore_returns_the_last_accepted_delivery() {
    let history = history();
    let accepted = restore(&history, &revision()).expect("an accepted delivery");
    assert_eq!(accepted.at, "2026-12-01T14:30:00Z");
    assert_eq!(accepted.digest, digest(b"the last accepted delivery"));
    // Another revision has no accepted delivery of its own, and this one is untouched by that.
    assert!(restore(&history, &RevisionId("bench-1".to_owned())).is_none());
}

#[test]
fn a_preview_precedes_any_write() {
    let at = revision();
    let mut delivery = delivery();
    delivery.files.insert(
        path("release/provisioning.json"),
        Produced::new(
            b"{\"serial\":\"0001\"}".to_vec(),
            vec![source("firmware/head/Cargo.toml")],
            "lince-worker 1 provision",
            &at,
        ).based_on(basis())
        .restricted(Sensitive::Credential),
    );

    let preview = delivery.preview();
    assert_eq!(preview.files.len(), 2);
    assert!(
        preview
            .files
            .iter()
            .all(|(_, role, producer)| *role == Role::Derived && !producer.is_empty())
    );
    assert_eq!(preview.parts, 2);
    assert_eq!(preview.unresolved, 0);
    assert_eq!(preview.excluded.len(), 1);
    assert!(preview.excluded[0].contains("release/provisioning.json"));
}

#[test]
fn a_tolerance_note_keeps_its_unit_and_its_order() {
    let feature = source("mechanical/carrier.json");
    let note = ToleranceNote::new(
        feature.clone(),
        Quantity::new(10.0, "mm"),
        Quantity::new(9.95, "mm"),
        Quantity::new(10.05, "mm"),
    )
    .expect("a dimension with limits in its own unit");
    assert!(note.admits(10.04));
    assert!(!note.admits(10.06));

    // Limits in another unit are refused, naming the feature.
    match ToleranceNote::new(
        feature.clone(),
        Quantity::new(10.0, "mm"),
        Quantity::new(9.95, "in"),
        Quantity::new(10.05, "in"),
    ) {
        Err(Error::Refused(reason)) => assert!(reason.contains("carrier.json"), "{reason}"),
        other => panic!("a tolerance is in the nominal's unit, got {other:?}"),
    }

    // Inverted limits are refused too.
    assert!(
        ToleranceNote::new(
            feature,
            Quantity::new(10.0, "mm"),
            Quantity::new(10.05, "mm"),
            Quantity::new(9.95, "mm"),
        )
        .is_err()
    );
}

#[test]
fn a_drawing_carries_dimensions_and_notes_with_no_view() {
    let mut delivery = delivery();
    delivery.tolerances = vec![
        ToleranceNote::new(
            source("mechanical/carrier.json"),
            Quantity::new(10.0, "mm"),
            Quantity::new(9.95, "mm"),
            Quantity::new(10.05, "mm"),
        )
        .expect("a bore dimension"),
    ];
    let drawing = delivery.drawing("card-2-sheet-1", &["section A-A", "assembly"]);
    assert_eq!(drawing.sheet, "card-2-sheet-1");
    assert_eq!(drawing.views.len(), 2);
    assert_eq!(drawing.dimensions.len(), 1);
    assert_eq!(drawing.notes.len(), 1);
    assert!(
        drawing.notes[0].contains("continuity"),
        "{:?}",
        drawing.notes
    );
}

/// 19, "keep planning separate from `crates/store/src/inventory.rs` postings", by construction:
/// no crate this library is built from depends on `store`, the crate that owns the inventory
/// postings, so no plan, preview or simulation here can reach one. Walks every normal and build
/// dependency given by path, directly or through `[workspace.dependencies]`, from this crate's
/// manifest down, and reads each manifest as written.
#[test]
fn no_crate_the_planning_is_built_from_depends_on_the_store() {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = here.join("../..");
    let read = |manifest: &Path| {
        std::fs::read_to_string(manifest)
            .unwrap_or_else(|why| panic!("{} reads: {why}", manifest.display()))
    };
    // `name = { … path = "…" … }` in a table, the path as written.
    let path_of = |value: &str| -> Option<String> {
        let at = value.find("path")?;
        let rest = value[at + 4..].trim_start().strip_prefix('=')?.trim_start();
        let rest = rest.strip_prefix('"')?;
        Some(rest[..rest.find('"')?].to_owned())
    };
    let workspace: Vec<(String, String)> = {
        let mut out = Vec::new();
        let mut inside = false;
        for line in read(&root.join("Cargo.toml")).lines() {
            let line = line.trim();
            if line.starts_with('[') {
                inside = line == "[workspace.dependencies]";
                continue;
            }
            if let (true, Some((name, value))) = (inside, line.split_once('='))
                && let Some(path) = path_of(value)
            {
                out.push((name.trim().to_owned(), path));
            }
        }
        out
    };
    assert!(
        workspace.iter().any(|(name, _)| name == "store"),
        "the workspace names the store crate, so the walk below would find it"
    );

    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut walk = vec![here.to_path_buf()];
    let mut names: BTreeSet<String> = BTreeSet::new();
    while let Some(dir) = walk.pop() {
        let dir = dir
            .canonicalize()
            .unwrap_or_else(|why| panic!("{} exists: {why}", dir.display()));
        if !seen.insert(dir.clone()) {
            continue;
        }
        let mut section = String::new();
        for line in read(&dir.join("Cargo.toml")).lines() {
            let line = line.trim();
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            if let Some(header) = line.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
                section = header.trim().to_owned();
                continue;
            }
            if section == "package" {
                if let Some(("name", value)) = line.split_once('=').map(|(k, v)| (k.trim(), v)) {
                    names.insert(value.trim().trim_matches('"').to_owned());
                }
                continue;
            }
            let built = ["dependencies", "build-dependencies"]
                .iter()
                .any(|kind| section == *kind || section.ends_with(&format!(".{kind}")));
            if !built {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let name = key.trim().trim_end_matches(".workspace").to_owned();
            let renamed = value.contains("package") && value.contains("\"store\"");
            assert!(
                name != "store" && !renamed,
                "{} depends on store, which posts inventory: planning must stay apart from it",
                dir.display()
            );
            if let Some(path) = path_of(value) {
                walk.push(dir.join(path));
            } else if (value.contains("workspace") || key.trim().ends_with(".workspace"))
                && let Some((_, path)) = workspace.iter().find(|(n, _)| *n == name)
            {
                walk.push(root.join(path));
            }
        }
    }
    assert!(names.contains("lince-ailuros-project"), "{names:?}");
    // The walk went past this crate: its own dependencies were read too.
    assert!(names.contains("lince-ailuros-package") && names.contains("lince-kernel"), "{names:?}");
    assert!(!names.contains("store"), "{names:?}");
}

/// 19, "Bind every output to the input revisions, units, origins, process assumptions and tool
/// versions. Include approved exceptions": an output that states no basis blocks publication by
/// name, and an exception travels only when it says what departs, who approved it and why.
#[test]
fn an_unbound_output_blocks_and_an_exception_needs_its_approver() {
    let at = revision();
    let mut delivery = delivery();
    assert!(delivery.blocks(&at, &Review::new()).iter().all(|b| !matches!(b, Blocking::Unbound { .. })));

    delivery.files.insert(
        path("release/stack.json"),
        Produced::new(
            b"{\"layers\":2}".to_vec(),
            vec![source("electronics/divider.kicad_pcb")],
            "lince-ecad 1 export_stack",
            &at,
        ),
    );
    let blocked = delivery.blocks(&at, &Review::new());
    assert!(
        blocked.contains(&Blocking::Unbound {
            path: "release/stack.json".to_owned()
        }),
        "{blocked:?}"
    );
    assert!(
        blocked
            .iter()
            .any(|b| b.to_string().contains("states no units, origin or process")),
        "{blocked:?}"
    );
    // A basis with a blank part binds nothing either.
    let half = Basis::new("mm", " ", "two-layer FR-4");
    assert!(!half.stated());
    let stack = delivery
        .files
        .get_mut(&path("release/stack.json"))
        .expect("the stack is there");
    stack.basis = Some(half);
    assert!(delivery.blocks(&at, &Review::new()).contains(&Blocking::Unbound {
        path: "release/stack.json".to_owned()
    }));
    let stack = delivery
        .files
        .get_mut(&path("release/stack.json"))
        .expect("the stack is there");
    stack.basis = Some(basis());
    assert!(
        delivery
            .blocks(&at, &Review::new())
            .iter()
            .all(|b| !matches!(b, Blocking::Unbound { .. }))
    );

    let exception = Exception {
        what: "J1 courtyard overlaps the mounting hole keepout by 0.2 mm".to_owned(),
        approved_by: "builder".to_owned(),
        reason: "the hole carries a nylon spacer, checked on the first unit".to_owned(),
    };
    for unexplained in [
        Exception { approved_by: " ".to_owned(), ..exception.clone() },
        Exception { reason: String::new(), ..exception.clone() },
        Exception { what: String::new(), ..exception.clone() },
        Exception { reason: "see /home/builder/notes.txt".to_owned(), ..exception.clone() },
    ] {
        assert!(matches!(delivery.approve(unexplained), Err(Error::Refused(_))));
    }
    delivery.approve(exception.clone()).expect("an explained exception is approved");
    assert!(matches!(delivery.approve(exception.clone()), Err(Error::Refused(_))), "once");
    assert_eq!(delivery.exceptions, vec![exception.clone()]);
    assert!(exception.text().contains("approved by builder"));
    // An exception blocks nothing: it is the reason something is accepted.
    assert_eq!(
        delivery.blocks(&at, &Review::new()),
        {
            let mut without = delivery.clone();
            without.exceptions.clear();
            without.blocks(&at, &Review::new())
        }
    );
}

