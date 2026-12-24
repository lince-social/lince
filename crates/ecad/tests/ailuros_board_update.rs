//! Ailuros 11, "Preview additions, removals and changed nets when the schematic changes. Match by
//! identity across renames. Keep unrelated tracks and placement locks. Offer deliberate
//! back-annotation for edits such as swapping equivalent pins. Reject an outdated proposal with
//! its conflicting edits visible", on the published divider card: its sheet is changed through
//! the KiCad codec, and the board is brought to it by `lince_ecad::kicad::update`.
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::edit::{self, Change, Edit, Target};
use lince_ecad::kicad::sexpr::Source;
use lince_ecad::kicad::update::{self, Item, Swap};
use lince_ecad::kicad::{Identities, Side};
use std::collections::BTreeMap;
use std::io::Read;

const SHEET: &str = "divider.kicad_sch";
const BOARD: &str = "divider.kicad_pcb";
const R1: &str = "9a510d2b-744a-40a6-aaeb-000000000101";
const R2: &str = "9a510d2b-744a-40a6-aaeb-000000000102";
const R1_SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000003";
const R2_SYMBOL: &str = "9a510d2b-744a-40a6-aaeb-000000000004";

/// The card's KiCad project, every file by its name inside the project.
fn files() -> BTreeMap<String, Vec<u8>> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/final/ailuros/examples/Divider.ailuros");
    let file = std::fs::File::open(&path).unwrap_or_else(|why| panic!("{why}"));
    let mut archive = zip::ZipArchive::new(file).unwrap_or_else(|why| panic!("{why}"));
    let mut out = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap_or_else(|why| panic!("{why}"));
        let Some(name) = entry
            .name()
            .expect("member name")
            .strip_prefix("electronics/")
            .map(str::to_owned)
        else {
            continue;
        };
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap_or_else(|why| panic!("{why}"));
        out.insert(name, bytes);
    }
    out
}

/// `edits` written into `files` as one guarded change set per file.
fn write(files: &mut BTreeMap<String, Vec<u8>>, edits: &[Edit]) {
    let mut sources = BTreeMap::new();
    for e in edits {
        if !sources.contains_key(&e.file) {
            let bytes = &files[&e.file];
            sources.insert(
                e.file.clone(),
                Source::parse(&e.file, bytes).unwrap_or_else(|why| panic!("{why}")),
            );
        }
    }
    let staged = edit::apply(&mut sources, edits).unwrap_or_else(|why| panic!("{why}"));
    files.extend(staged.bytes);
}

fn on(file: &str, target: Target, change: Change) -> Edit {
    Edit {
        file: file.to_owned(),
        target,
        change,
    }
}

fn board(files: &BTreeMap<String, Vec<u8>>) -> BoardFile {
    BoardFile::parse(BOARD, &files[BOARD]).unwrap_or_else(|why| panic!("{why}"))
}

fn propose(files: &BTreeMap<String, Vec<u8>>) -> update::Proposal {
    let wanted = update::wanted(files).unwrap_or_else(|why| panic!("{why}"));
    update::propose(&board(files), BOARD, &wanted, &mut Identities::seeded("update"))
        .unwrap_or_else(|why| panic!("{why}"))
}

/// The published card agrees with its sheet: nothing to do, and everything is kept.
#[test]
fn the_published_card_needs_no_update() {
    let files = files();
    let wanted = update::wanted(&files).unwrap_or_else(|why| panic!("{why}"));
    let names: Vec<&str> = wanted.iter().map(|w| w.reference.as_str()).collect();
    assert_eq!(names, ["J1", "R1", "R2"]);
    let proposal = propose(&files);
    assert!(proposal.is_empty(), "{:?}", proposal.items);
    assert_eq!(
        (proposal.kept.placements, proposal.kept.tracks, proposal.kept.vias),
        (3, 5, 1)
    );
}

/// R2 renamed R3 on the sheet is the same placement renamed on the board: matched by its
/// instance path, its pose and every track stay, and a second proposal finds nothing to do.
#[test]
fn a_renamed_part_keeps_its_placement_and_tracks() {
    let mut files = files();
    write(
        &mut files,
        &[on(
            SHEET,
            Target::Symbol {
                uuid: R2_SYMBOL.to_owned(),
            },
            Change::RenameReference {
                reference: "R3".to_owned(),
            },
        )],
    );
    let before = board(&files);
    let proposal = propose(&files);
    assert_eq!(
        proposal.items,
        [Item::Rename {
            from: "R2".to_owned(),
            to: "R3".to_owned()
        }]
    );
    assert_eq!(proposal.edits.len(), 1, "one property, nothing removed or added");
    write(&mut files, &proposal.edits);
    let after = board(&files);
    let r3 = after.placement(R2).expect("the same placement");
    assert_eq!(r3.reference(), Some("R3"));
    assert_eq!(r3.at, before.placement(R2).expect("R2").at);
    let tracks = |b: &BoardFile| -> Vec<(String, [i64; 2], [i64; 2], Option<String>)> {
        b.segments()
            .iter()
            .map(|s| (s.uuid.clone(), s.start, s.end, s.net.clone()))
            .collect()
    };
    assert_eq!(tracks(&after), tracks(&before), "every track kept");
    assert!(propose(&files).is_empty(), "the board now agrees");
}

/// R2 removed from the sheet removes its placement and nothing else: its tracks stay. Locked,
/// the placement is kept and named instead.
#[test]
fn a_removed_part_goes_unless_it_is_locked() {
    let mut files = files();
    write(
        &mut files,
        &[on(
            SHEET,
            Target::Symbol {
                uuid: R2_SYMBOL.to_owned(),
            },
            Change::RemoveSymbol,
        )],
    );
    let proposal = propose(&files);
    assert_eq!(
        proposal.items,
        [Item::Remove {
            reference: "R2".to_owned()
        }]
    );
    assert_eq!((proposal.kept.tracks, proposal.kept.vias), (5, 1));
    let mut removed = files.clone();
    write(&mut removed, &proposal.edits);
    let after = board(&removed);
    assert!(after.placement(R2).is_none());
    assert_eq!(after.segments().len(), 5, "R2's tracks stay");

    let text = String::from_utf8(files[BOARD].clone()).expect("text");
    let anchor = format!("(uuid \"{R2}\")");
    files.insert(
        BOARD.to_owned(),
        text.replacen(&anchor, &format!("{anchor} (locked yes)"), 1)
            .into_bytes(),
    );
    assert!(board(&files).placement(R2).expect("R2").locked);
    let kept = propose(&files);
    assert_eq!(
        kept.items,
        [Item::Locked {
            reference: "R2".to_owned(),
            why: "its symbol is gone from the sheet; remove it deliberately".to_owned()
        }]
    );
    assert!(kept.edits.is_empty());
}

/// A part the board does not carry is added on the front in the first free room, with the nets
/// the sheet gives its pins and the instance path that matches it from then on.
#[test]
fn a_missing_part_is_added_in_free_room_with_its_nets() {
    let mut files = files();
    write(
        &mut files,
        &[on(
            BOARD,
            Target::Placement {
                uuid: R2.to_owned(),
            },
            Change::RemoveFootprint,
        )],
    );
    let proposal = propose(&files);
    // R_Test pad 2 is 2.54 mm above the front-side anchor and has a
    // 0.6 mm half-width. Row 3 is the first 1.27 mm grid row that fits.
    assert_eq!(
        proposal.items,
        [Item::Add {
            reference: "R2".to_owned(),
            lib_id: "Ailuros:R_Test".to_owned(),
            at: [1_270_000, 3_810_000],
        }]
    );
    write(&mut files, &proposal.edits);
    let after = board(&files);
    let r2 = after
        .placements()
        .iter()
        .find(|p| p.reference() == Some("R2"))
        .expect("R2 is back");
    assert_eq!((r2.at, r2.side), ([1_270_000, 3_810_000], Side::Front));
    let centres: BTreeMap<_, _> = r2.footprint.pads.iter()
        .map(|pad| (pad.number.as_str(), r2.pad_at(pad)))
        .collect();
    assert_eq!(centres["1"], [1_270_000, 3_810_000]);
    assert_eq!(centres["2"], [1_270_000, 1_270_000]);
    assert_eq!(r2.path.as_deref(), Some(format!("/{R2_SYMBOL}").as_str()));
    assert_eq!(
        r2.nets,
        BTreeMap::from([
            ("1".to_owned(), "SENSE".to_owned()),
            ("2".to_owned(), "RET".to_owned())
        ])
    );
    assert!(propose(&files).is_empty());
}

/// SENSE renamed MID on the sheet renames the net with its copper: every pad, track and via,
/// listed once as a renamed net.
#[test]
fn a_renamed_net_is_renamed_with_its_tracks_and_via() {
    let mut files = files();
    let rename = |uuid: &str| {
        on(
            SHEET,
            Target::Label {
                uuid: uuid.to_owned(),
            },
            Change::RenameLabel {
                text: "MID".to_owned(),
            },
        )
    };
    write(
        &mut files,
        &[
            rename("193f74ea-7de0-4332-938f-bfbb00e8a8ab"),
            rename("9a510d2b-744a-40a6-aaeb-000000000041"),
        ],
    );
    let proposal = propose(&files);
    assert_eq!(
        proposal.items,
        [Item::RenameNet {
            from: "SENSE".to_owned(),
            to: "MID".to_owned(),
            pads: 3,
            copper: 4
        }]
    );
    assert_eq!((proposal.kept.tracks, proposal.kept.vias), (2, 0));
    write(&mut files, &proposal.edits);
    let after = board(&files);
    assert_eq!(
        after
            .segments()
            .iter()
            .filter(|s| s.net.as_deref() == Some("MID"))
            .count(),
        3
    );
    assert_eq!(after.vias()[0].net.as_deref(), Some("MID"));
    assert!(propose(&files).is_empty());
}

/// R1's two pads exchanged on the board are a swap: the proposal would set them back, and the
/// deliberate alternative turns R1 half a turn on the sheet, after which the sheet agrees with
/// the board. J1's three pins are not equivalent, so a swap on J1 is not carried back.
#[test]
fn a_swap_of_equivalent_pins_is_back_annotated_deliberately() {
    let mut files = files();
    let net = |footprint: &str, pad: &str, net: &str| {
        on(
            BOARD,
            Target::Pad {
                footprint: footprint.to_owned(),
                pad: pad.to_owned(),
            },
            Change::SetPadNet {
                net: net.to_owned(),
            },
        )
    };
    write(&mut files, &[net(R1, "1", "SENSE"), net(R1, "2", "VIN")]);
    let proposal = propose(&files);
    let swap = Swap {
        reference: "R1".to_owned(),
        path: format!("/{R1_SYMBOL}"),
        pads: ["1".to_owned(), "2".to_owned()],
        nets: ["SENSE".to_owned(), "VIN".to_owned()],
    };
    assert_eq!(proposal.swaps, [swap.clone()]);
    assert_eq!(proposal.items.len(), 2, "{:?}", proposal.items);
    let back = update::back_annotate(&files, &swap).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        back.change,
        Change::MovePlacement {
            to: [101_600_000, 44_450_000],
            rotation_mdeg: 180_000
        }
    );
    write(&mut files, &[back]);
    assert!(propose(&files).is_empty(), "the sheet now agrees with the board");

    let j1 = Swap {
        reference: "J1".to_owned(),
        path: "/9a510d2b-744a-40a6-aaeb-000000000002".to_owned(),
        pads: ["1".to_owned(), "2".to_owned()],
        nets: ["SENSE".to_owned(), "VIN".to_owned()],
    };
    let refused = update::back_annotate(&files, &j1).expect_err("J1 has three pins");
    assert!(refused.starts_with("J1 cannot carry the swap back: "), "{refused}");
}

/// A proposal read before the board changed is outdated: the object it edits that changed since
/// is named with how, and a change it does not rely on is not a conflict.
#[test]
fn an_outdated_proposal_names_its_conflicting_edit() {
    let mut files = files();
    write(
        &mut files,
        &[on(
            SHEET,
            Target::Symbol {
                uuid: R2_SYMBOL.to_owned(),
            },
            Change::RenameReference {
                reference: "R3".to_owned(),
            },
        )],
    );
    let proposal = propose(&files);
    let mut moved = files.clone();
    let shift = |uuid: &str, to: [i64; 2]| {
        on(
            BOARD,
            Target::Placement {
                uuid: uuid.to_owned(),
            },
            Change::MoveFootprint {
                to,
                rotation_mdeg: 0,
                side: Side::Back,
            },
        )
    };
    write(&mut moved, &[shift(R1, [22_000_000, 5_000_000])]);
    assert!(
        proposal.conflicts(&board(&moved)).is_empty(),
        "R1 is not what the proposal edits"
    );
    write(&mut moved, &[shift(R2, [31_000_000, 7_540_000])]);
    assert_eq!(
        proposal.conflicts(&board(&moved)),
        ["R2 was moved since the proposal, from (30, 7.54) mm at 0° to (31, 7.54) mm at 0°"]
    );
}
