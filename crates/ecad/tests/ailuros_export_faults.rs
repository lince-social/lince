//! The two known board-export faults of `institute/trails/final/ailuros/11-boards.lingua`
//! ("Known export faults"), written as tests before their fix.
//!
//! 1. **A slot is a slot in every delivered format.** Its width, length, direction and offset
//!    from the land reach the drill file and the IPC-2581C document, turned with its part and
//!    mirrored on the back. IPC-D-356A cannot state a slot, so the release review refuses a board
//!    that has one and names the pad.
//! 2. **IPC-2581C angles turn the way its positions do.** That document reverses y, so every angle
//!    it states is reversed too, and a mirrored part follows the standard's own order: rotate,
//!    then mirror x.
//!
//! Every expectation here is computed from first principles in this file: the placement transform
//! the crate documents (reflect across the package's own x axis on the back, then turn
//! counter-clockwise) and the conventions of each format. The delivered files are read as text.
use lince_ecad::{
    Document, Hole, Instance, Land, LayerSet, Net, Part, Pin, Point, Role, Side, Terminal,
    exact_nm,
    fabrication::{export, export_ipc2581},
    fabrication_review::{ReadLimits, blocks_placement, blocks_release, compare, readback_ipc2581},
    prototype::divider_board,
    routing::Layers,
};
use std::collections::BTreeMap;

/// Rounding to the nanometre happens once in the export and once here: three is plenty.
const TOLERANCE_NM: f64 = 3.;

/// Where the extra occurrence of each card stands. Its first pad sits on the occurrence's own
/// origin, so that pad lands on whole micrometres at every angle and IPC-D-356 can state it.
const SLOTTED_AT: Point = [34_000_000, 18_000_000];
const TURNED_AT: Point = [35_000_000, 20_000_000];

/// A package-local vector placed on the board: reflected across the package's x axis when the
/// part is mirrored onto the back, then turned counter-clockwise by the placement. This is the
/// transform `Instance` documents, restated here so no crate code is consulted.
fn place(v: [f64; 2], turn_mdeg: i32, mirrored: bool) -> [f64; 2] {
    let [x, y] = v;
    let y = if mirrored { -y } else { y };
    let (s, c) = (f64::from(turn_mdeg) / 1000.).to_radians().sin_cos();
    [x * c - y * s, x * s + y * c]
}

/// A vector turned counter-clockwise by `degrees`.
fn rotate([x, y]: [f64; 2], degrees: f64) -> [f64; 2] {
    let (s, c) = degrees.to_radians().sin_cos();
    [x * c - y * s, x * s + y * c]
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= TOLERANCE_NM && (a[1] - b[1]).abs() <= TOLERANCE_NM
}

fn as_f64(p: Point) -> [f64; 2] {
    [p[0] as f64, p[1] as f64]
}

/// An exact decimal of millimetres, as nanometres.
fn nm(text: &str) -> i64 {
    exact_nm(text).unwrap_or_else(|e| panic!("{e}"))
}

/// The value of attribute `name` on the first `<element ` tag of `line`.
fn attr(line: &str, element: &str, name: &str) -> Option<String> {
    let start = line.find(&format!("<{element} "))?;
    let tag = &line[start..start + line[start..].find('>')?];
    let key = format!(" {name}=\"");
    let at = tag.find(&key)? + key.len();
    Some(tag[at..at + tag[at..].find('"')?].to_owned())
}

/// The one line of an IPC-2581 document that carries every marker.
fn line_with<'a>(xml: &'a str, markers: &[&str]) -> Option<&'a str> {
    xml.lines().find(|l| markers.iter().all(|m| l.contains(m)))
}

/// The card with one more occurrence, `U4`: a 3 by 1.6 mm through-hole land with a 2 by 0.8 mm
/// slot `offset` from its centre, turned `turn_mdeg` and mirrored or not. A `tall` package stands
/// the land and the slot upright in its own frame, with the offset's axes swapped, so the slot's
/// long axis is the package's y axis: the axis the reflection onto the back reverses.
fn slotted_card(turn_mdeg: i32, mirrored: bool, offset: Point, tall: bool) -> Document {
    let mut doc = divider_board().expect("the accepted card");
    let revision = doc.revision();
    let (land, slot, offset) = if tall {
        (
            [1_600_000, 3_000_000],
            [800_000, 2_000_000],
            [offset[1], offset[0]],
        )
    } else {
        ([3_000_000, 1_600_000], [2_000_000, 800_000], offset)
    };
    doc.edit(revision, |d| {
        let land = Land::Rect { size: land };
        d.parts.insert(
            9,
            Part {
                library: "Ailuros".into(),
                version: "1".into(),
                license: "CC-BY-4.0".into(),
                symbol: "Slotted".into(),
                footprint: "Slotted".into(),
                terminals: BTreeMap::from([(
                    1,
                    Terminal {
                        label: "1".into(),
                        pin: "1".into(),
                        pad: "1".into(),
                        pins: vec!["1".into()],
                        role: Role::Passive,
                        offset: [0, 0],
                        diameter: land.min_extent(),
                        drill: 800_000,
                        side: Side::Both,
                        layers: LayerSet::for_side(&Side::Both),
                        land,
                        hole: Hole::Slot { size: slot, offset },
                        ..Terminal::default()
                    },
                )]),
            },
        );
        let mut i = Instance::placed(9, 1, "U4".into(), [0, 0], SLOTTED_AT);
        i.rotation_mdeg = turn_mdeg;
        i.mirrored = mirrored;
        d.instances.insert(4, i);
        d.nets.insert(
            4,
            Net {
                name: "SLOT".into(),
                pins: [Pin {
                    instance: 4,
                    terminal: 1,
                }]
                .into(),
            },
        );
        Ok(())
    })
    .expect("the slotted occurrence is authored");
    doc
}

/// The slot of [`slotted_card`] on the board, from first principles: its centre, the unit
/// direction of its long axis, its width and its length, in nanometres.
fn board_slot(
    turn_mdeg: i32,
    mirrored: bool,
    offset: Point,
    tall: bool,
) -> ([f64; 2], [f64; 2], i64, i64) {
    // The offset and the long axis as the package states them.
    let (offset, axis) = if tall {
        ([offset[1], offset[0]], [0., 1.])
    } else {
        (offset, [1., 0.])
    };
    let local = place(as_f64(offset), turn_mdeg, mirrored);
    let centre = [
        SLOTTED_AT[0] as f64 + local[0],
        SLOTTED_AT[1] as f64 + local[1],
    ];
    (centre, place(axis, turn_mdeg, mirrored), 800_000, 2_000_000)
}

/// Every slot case the spec names: 0, 90 and 30 degrees, both faces, with and without an
/// offset; and the tall package at 30 degrees on both faces.
fn slot_cases() -> Vec<(i32, bool, Point, bool)> {
    let mut cases = Vec::new();
    for turn in [0, 90_000, 30_000] {
        for mirrored in [false, true] {
            for offset in [[0, 0], [300_000, 100_000]] {
                cases.push((turn, mirrored, offset, false));
            }
        }
    }
    for mirrored in [false, true] {
        cases.push((30_000, mirrored, [300_000, 100_000], true));
    }
    cases
}

/// Every routed slot of an XNC drill file: the tool diameter and the two ends of its path, carried
/// back to the board frame (the file states y up, as KiCad's own drill file does).
fn routs(xnc: &str) -> Vec<(i64, [Point; 2])> {
    let (header, body) = xnc.split_once("\n%\n").expect("an XNC header");
    let tools: BTreeMap<&str, i64> = header
        .lines()
        .filter_map(|l| {
            let (t, c) = l.split_once('C')?;
            t.starts_with('T').then(|| (t, nm(c)))
        })
        .collect();
    let xy = |s: &str| -> Point {
        let (x, y) = s
            .strip_prefix('X')
            .and_then(|s| s.split_once('Y'))
            .unwrap_or_else(|| panic!("a coordinate pair, not {s:?}"));
        [nm(x), -nm(y)]
    };
    let (mut tool, mut start, mut end) = (None, None, None);
    let mut out = Vec::new();
    for line in body.lines() {
        if line.starts_with('T') {
            tool = Some(tools[line]);
        } else if let Some(p) = line.strip_prefix("G00") {
            start = Some(xy(p));
        } else if let Some(p) = line.strip_prefix("G01") {
            end = Some(xy(p));
        } else if line == "M16" {
            out.push((
                tool.expect("a selected tool"),
                [
                    start.take().expect("G00 opens the path"),
                    end.take().expect("G01 ends it"),
                ],
            ));
        }
    }
    out
}

/// Every drill hit of an XNC drill file: the tool diameter and the point, in the board frame.
fn hits(xnc: &str) -> Vec<(i64, Point)> {
    let (header, body) = xnc.split_once("\n%\n").expect("an XNC header");
    let tools: BTreeMap<&str, i64> = header
        .lines()
        .filter_map(|l| {
            let (t, c) = l.split_once('C')?;
            t.starts_with('T').then(|| (t, nm(c)))
        })
        .collect();
    let mut tool = None;
    let mut out = Vec::new();
    for line in body.lines() {
        if line.starts_with('T') {
            tool = Some(tools[line]);
        } else if let Some((x, y)) = line.strip_prefix('X').and_then(|s| s.split_once('Y')) {
            out.push((tool.expect("a selected tool"), [nm(x), -nm(y)]));
        }
    }
    out
}

/// **Fault 1, the drill file.** XNC (Ucamco, rev. 2019.02.16, sections 2.3, 2.5 and 3.7 to 3.12)
/// states a slot as a rout: the slot width's tool is set down at one end of the centre line,
/// routed to the other and lifted. The ends are the slot's own centre line on the board — turned
/// with the part, reflected on the back, displaced by the slot's offset — and the slot is no
/// longer a round hole of its narrow width at the land centre. The independent review reads it
/// back and accepts it.
#[test]
fn a_slot_is_routed_in_the_drill_file_along_its_true_centre_line() {
    for (turn, mirrored, offset, tall) in slot_cases() {
        let case = format!("turn {turn} mdeg, mirrored {mirrored}, offset {offset:?}, tall {tall}");
        let doc = slotted_card(turn, mirrored, offset, tall);
        let files = export(&doc, doc.revision()).expect("the two-layer delivery");
        let xnc = &files["plated.xnc"];
        let (centre, dir, width, length) = board_slot(turn, mirrored, offset, tall);
        let half = (length - width) as f64 / 2.;
        let ends = [
            [centre[0] - half * dir[0], centre[1] - half * dir[1]],
            [centre[0] + half * dir[0], centre[1] + half * dir[1]],
        ];
        let routed = routs(xnc);
        assert_eq!(
            routed.len(),
            1,
            "{case}: the slot of U4.1 is routed once, with tool, start and end:\n{xnc}"
        );
        let (tool, [a, b]) = routed[0];
        assert_eq!(tool, width, "{case}: the rout tool is the slot's width");
        let (a, b) = (as_f64(a), as_f64(b));
        assert!(
            (near(a, ends[0]) && near(b, ends[1])) || (near(a, ends[1]) && near(b, ends[0])),
            "{case}: the rout runs {a:?} to {b:?}, the slot's centre line is {ends:?}"
        );
        assert!(
            !hits(xnc)
                .iter()
                .any(|(d, p)| *d == width && *p == SLOTTED_AT),
            "{case}: no round hole of the slot's width is drilled at the land centre:\n{xnc}"
        );
        compare(&doc, &files)
            .unwrap_or_else(|e| panic!("{case}: the review reads the routed slot back: {e}"));
    }
}

/// **Fault 1, IPC-2581C.** The schema's `SlotCavity` (a `Set` member: `Location`, an optional
/// `Xform`, one feature) carries the slot as an `Oval` whose width is its length, at the slot's
/// own centre. The document reverses y, so that centre is written at (x, -y) and the oval's
/// rotation is the slot's board angle reversed. No round `Hole` is written for the pad.
#[test]
fn a_slot_is_a_slot_cavity_in_ipc2581_in_the_documents_own_frame() {
    for (turn, mirrored, offset, tall) in slot_cases() {
        let case = format!("turn {turn} mdeg, mirrored {mirrored}, offset {offset:?}, tall {tall}");
        let doc = slotted_card(turn, mirrored, offset, tall);
        let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
        assert!(
            line_with(&xml, &["<Hole ", "name=\"U4.1\""]).is_none(),
            "{case}: the slot is not a round hole any more:\n{xml}"
        );
        let slot = line_with(&xml, &["<SlotCavity ", "name=\"U4.1\""])
            .unwrap_or_else(|| panic!("{case}: U4.1 has a SlotCavity:\n{xml}"));
        let (centre, dir, width, length) = board_slot(turn, mirrored, offset, tall);
        let at = [
            nm(&attr(slot, "Location", "x").expect("x")) as f64,
            -nm(&attr(slot, "Location", "y").expect("y")) as f64,
        ];
        assert!(
            near(at, centre),
            "{case}: {at:?} is the slot centre {centre:?}: {slot}"
        );
        assert_eq!(
            nm(&attr(slot, "Oval", "width").expect("width")),
            length,
            "{case}: the oval's width is the slot's length: {slot}"
        );
        assert_eq!(
            nm(&attr(slot, "Oval", "height").expect("height")),
            width,
            "{case}: its height is the slot's width: {slot}"
        );
        let rho: f64 = attr(slot, "Xform", "rotation")
            .map_or(0., |r| r.parse().expect("a rotation in degrees"));
        // The oval's long axis in the document, carried back to the board by reversing y.
        let axis = rotate([1., 0.], rho);
        let back = [axis[0], -axis[1]];
        assert!(
            (back[0] * dir[1] - back[1] * dir[0]).abs() < 1e-9,
            "{case}: rotation {rho} lays the oval along {back:?}, the slot runs along {dir:?}"
        );
        readback_ipc2581(&xml, ReadLimits::default())
            .unwrap_or_else(|e| panic!("{case}: the delivery reads back: {e}"));
    }
}

/// **Fault 1, the release.** An IPC-D-356A test record has one hole field, a diameter, at one
/// point, the land's; it cannot state a slot's length, direction or offset. So a board with a
/// slot may not be released, and the review names the pad. Everything else about the delivery is
/// correct, so that is the only reason.
#[test]
fn a_board_with_a_slot_is_refused_by_pad_while_ipc_d356_cannot_state_one() {
    for (turn, mirrored) in [(0, false), (30_000, true)] {
        let doc = slotted_card(turn, mirrored, [300_000, 100_000], false);
        let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
        let back = readback_ipc2581(&xml, ReadLimits::default()).expect("the readback");
        let blocked = blocks_release(&back, &doc, true, "sha", "sha");
        assert_eq!(
            blocked.len(),
            1,
            "turn {turn}, mirrored {mirrored}: one reason, the slot: {blocked:?}"
        );
        assert_eq!(blocked[0].objects, ["U4.1".to_string()], "named by its pad");
        assert!(
            blocked[0].reason.contains("IPC-D-356"),
            "the format that cannot state it is named: {}",
            blocked[0].reason
        );
    }
    let doc = divider_board().expect("the accepted card");
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
    let back = readback_ipc2581(&xml, ReadLimits::default()).expect("the readback");
    assert_eq!(
        blocks_release(&back, &doc, true, "sha", "sha"),
        vec![],
        "a board without a slot still publishes"
    );
}

/// **Fault 1, the review.** A slot moved in the drill file, or drilled back as the round hole the
/// old exporter wrote, fails the file review; a slot turned the wrong way in IPC-2581C blocks the
/// release by its pad.
#[test]
fn the_review_refuses_a_slot_delivered_wrong() {
    let doc = slotted_card(30_000, true, [300_000, 100_000], false);
    let files = export(&doc, doc.revision()).expect("the two-layer delivery");
    let xnc = files["plated.xnc"].clone();
    let end = xnc
        .lines()
        .find(|l| l.starts_with("G01X"))
        .unwrap_or_else(|| panic!("the slot is routed:\n{xnc}"))
        .to_owned();
    let (x, y) = end["G01X".len()..].split_once('Y').expect("an end point");
    let moved = format!("G01X{}Y{y}", lince_ecad_mm(nm(x) + 100_000));
    let mut broken = files.clone();
    broken.insert("plated.xnc".into(), xnc.replace(&end, &moved));
    let Err(why) = compare(&doc, &broken) else {
        panic!("a slot 0.1 mm long of its true end is refused");
    };
    assert!(why.contains("slot"), "the refusal is about the slot: {why}");

    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
    let slot = line_with(&xml, &["<SlotCavity ", "name=\"U4.1\""])
        .unwrap_or_else(|| panic!("U4.1 has a SlotCavity:\n{xml}"));
    let rho = attr(slot, "Xform", "rotation").expect("a turned slot states its rotation");
    let turned = slot.replace(
        &format!("<Xform rotation=\"{rho}\"/>"),
        "<Xform rotation=\"45\"/>",
    );
    let back =
        readback_ipc2581(&xml.replace(slot, &turned), ReadLimits::default()).expect("the readback");
    let blocked = blocks_release(&back, &doc, true, "sha", "sha");
    assert!(
        blocked.iter().any(|b| b.objects == ["U4.1".to_string()]
            && b.reason.contains("slot")
            && !b.reason.contains("IPC-D-356")),
        "a slot turned the wrong way is its own reason, by pad: {blocked:?}"
    );
}

/// Nanometres as the six-decimal millimetres the drill file writes.
fn lince_ecad_mm(n: i64) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let n = n.unsigned_abs();
    format!("{sign}{}.{:06}", n / 1_000_000, n % 1_000_000)
}

/// The card with one more occurrence, `U4`: a 2 by 1 mm rectangular land turned `land_mdeg` in
/// its package on the occurrence's origin, and a 0.6 mm round land 3 mm up the package's y axis.
/// Each is its own net, so the delivery's continuity is exactly what the copper shows.
fn turned_card(land_mdeg: i32, turn_mdeg: i32, mirrored: bool) -> Document {
    let mut doc = divider_board().expect("the accepted card");
    let revision = doc.revision();
    doc.edit(revision, |d| {
        let surface = |pin: &str, offset: Point, land: Land, mdeg: i32| Terminal {
            label: pin.into(),
            pin: pin.into(),
            pad: pin.into(),
            pins: vec![pin.into()],
            role: Role::Passive,
            offset,
            diameter: land.min_extent(),
            side: Side::Top,
            layers: LayerSet::for_side(&Side::Top),
            land,
            hole: Hole::None,
            rotation_mdeg: mdeg,
            ..Terminal::default()
        };
        d.parts.insert(
            9,
            Part {
                library: "Ailuros".into(),
                version: "1".into(),
                license: "CC-BY-4.0".into(),
                symbol: "Turned".into(),
                footprint: "Turned".into(),
                terminals: BTreeMap::from([
                    (
                        1,
                        surface(
                            "1",
                            [0, 0],
                            Land::Rect {
                                size: [2_000_000, 1_000_000],
                            },
                            land_mdeg,
                        ),
                    ),
                    (
                        2,
                        surface("2", [0, 3_000_000], Land::Circle { diameter: 600_000 }, 0),
                    ),
                ]),
            },
        );
        let mut i = Instance::placed(9, 1, "U4".into(), [0, 0], TURNED_AT);
        i.rotation_mdeg = turn_mdeg;
        i.mirrored = mirrored;
        d.instances.insert(4, i);
        for (net, name, terminal) in [(4, "U4A", 1), (5, "U4B", 2)] {
            d.nets.insert(
                net,
                Net {
                    name: name.into(),
                    pins: [Pin {
                        instance: 4,
                        terminal,
                    }]
                    .into(),
                },
            );
        }
        Ok(())
    })
    .expect("the turned occurrence is authored");
    doc
}

/// The four corners of U4.1 rebuilt from the IPC-2581C document alone: the pad's `Location`, its
/// `RectCenter` primitive's own `width` by `height`, turned counter-clockwise by the rotation of
/// the pad's `Xform` (IPC-2581C section 3.3.2), and carried back to the board by reversing y as
/// the document's positions are.
fn ipc2581_corners(xml: &str) -> Vec<[f64; 2]> {
    let pad = line_with(xml, &["<Pad>", "<PinRef componentRef=\"U4\" pin=\"1\"/>"])
        .unwrap_or_else(|| panic!("U4.1 is delivered:\n{xml}"));
    let at = [
        nm(&attr(pad, "Location", "x").expect("x")) as f64,
        nm(&attr(pad, "Location", "y").expect("y")) as f64,
    ];
    let w = nm(&attr(pad, "RectCenter", "width").expect("width")) as f64 / 2.;
    let h = nm(&attr(pad, "RectCenter", "height").expect("height")) as f64 / 2.;
    let rho: f64 = attr(pad, "Xform", "rotation").map_or(0., |r| r.parse().expect("degrees"));
    [[-w, -h], [w, -h], [w, h], [-w, h]]
        .into_iter()
        .map(|c| {
            let v = rotate(c, rho);
            [at[0] + v[0], -(at[1] + v[1])]
        })
        .collect()
}

/// Whether two corner lists are the same points in any order.
fn same_corners(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| near(*p, *q)))
}

/// **Fault 2, the pad.** An asymmetric rectangular land at 90 and 30 degrees, turned by its
/// placement or inside its package, on either face: its corners rebuilt from the IPC-2581C file
/// alone are the corners it has on the board. A square land could not show this.
#[test]
fn an_ipc2581_pad_rebuilds_its_board_corners_from_the_file_alone() {
    for (land, turn, mirrored) in [
        (0, 90_000, false),
        (0, 30_000, false),
        (0, 90_000, true),
        (0, 30_000, true),
        (30_000, 0, false),
        (30_000, 90_000, false),
        (30_000, 90_000, true),
    ] {
        let doc = turned_card(land, turn, mirrored);
        let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
        let board: Vec<[f64; 2]> = doc
            .design()
            .pad_outline(Pin {
                instance: 4,
                terminal: 1,
            })
            .expect("the land on the board")
            .into_iter()
            .map(as_f64)
            .collect();
        let rebuilt = ipc2581_corners(&xml);
        assert!(
            same_corners(&rebuilt, &board),
            "land {land}, turn {turn}, mirrored {mirrored}: the file's corners {rebuilt:?} are \
             the board's {board:?}"
        );
    }
}

/// The `<Component>` of U4 and where IPC-2581C puts a package-local point by it: the local point
/// in the document's own frame (y reversed, as every position in it), turned counter-clockwise by
/// its `Xform`'s `rotation`, then `mirror`ed by setting x to -x (IPC-2581C section 3.3: "1) modify the origin;
/// 2) apply rotation; 3) mirror image; and 4) scale", section 3.3.3 and its Figure 3), then moved
/// to the component's `Location`.
fn ipc2581_pin(xml: &str, local: Point) -> [f64; 2] {
    let part = line_with(xml, &["<Component ", "refDes=\"U4\""])
        .unwrap_or_else(|| panic!("U4 is placed:\n{xml}"));
    let at = [
        nm(&attr(part, "Location", "x").expect("x")) as f64,
        nm(&attr(part, "Location", "y").expect("y")) as f64,
    ];
    let rho: f64 = attr(part, "Xform", "rotation").map_or(0., |r| r.parse().expect("deg"));
    let mirror = attr(part, "Xform", "mirror").as_deref() == Some("true");
    let v = rotate([local[0] as f64, -(local[1] as f64)], rho);
    let v = if mirror { [-v[0], v[1]] } else { v };
    [at[0] + v[0], at[1] + v[1]]
}

/// **Fault 2, the component.** U4's stated rotation and mirror, applied by the standard's own rule
/// to its second pin's package offset, put that pin on the `Pad` the same document delivers for
/// it, and on the board. At 30 degrees on the back this is neither the board angle nor its
/// negation: the standard mirrors x after turning, the crate reflects y before.
#[test]
fn an_ipc2581_component_rotation_and_mirror_rebuild_its_pins() {
    for (turn, mirrored) in [
        (0, false),
        (90_000, false),
        (30_000, false),
        (0, true),
        (90_000, true),
        (30_000, true),
    ] {
        let doc = turned_card(0, turn, mirrored);
        let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
        let pad = line_with(&xml, &["<Pad>", "<PinRef componentRef=\"U4\" pin=\"2\"/>"])
            .unwrap_or_else(|| panic!("U4.2 is delivered:\n{xml}"));
        let delivered = [
            nm(&attr(pad, "Location", "x").expect("x")) as f64,
            nm(&attr(pad, "Location", "y").expect("y")) as f64,
        ];
        let rebuilt = ipc2581_pin(&xml, [0, 3_000_000]);
        assert!(
            near(rebuilt, delivered),
            "turn {turn}, mirrored {mirrored}: U4's placement puts pin 2 at {rebuilt:?}, the \
             document delivers it at {delivered:?}"
        );
        let on_board = place([0., 3_000_000.], turn, mirrored);
        let board = [
            TURNED_AT[0] as f64 + on_board[0],
            -(TURNED_AT[1] as f64 + on_board[1]),
        ];
        assert!(near(delivered, board), "and that is the board's {board:?}");
    }
}

/// **Fault 2, the release.** The corrected delivery publishes; the board-frame angles the old
/// exporter wrote, restated on U4's pad or on U4 itself, each block the release by name.
#[test]
fn the_release_review_refuses_the_angles_the_old_exporter_wrote() {
    for mirrored in [false, true] {
        let doc = turned_card(0, 30_000, mirrored);
        let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
        let read = |xml: &str| readback_ipc2581(xml, ReadLimits::default()).expect("readback");
        assert_eq!(
            blocks_release(&read(&xml), &doc, true, "sha", "sha"),
            vec![],
            "mirrored {mirrored}: the corrected delivery publishes"
        );

        let pad =
            line_with(&xml, &["<Pad>", "<PinRef componentRef=\"U4\" pin=\"1\"/>"]).expect("U4.1");
        let stated = attr(pad, "Xform", "rotation").expect("a stated angle");
        // The old exporter stated the land's board-frame angle, unreversed: 30 degrees either way.
        let old_pad = pad.replace(&format!("rotation=\"{stated}\""), "rotation=\"30\"");
        assert_ne!(
            old_pad, pad,
            "mirrored {mirrored}: the export no longer states 30: {pad}"
        );
        let blocked = blocks_release(&read(&xml.replace(pad, &old_pad)), &doc, true, "s", "s");
        assert!(
            blocked.iter().any(|b| b.objects == ["U4.1".to_string()]),
            "mirrored {mirrored}: the old pad angle is refused by pad: {blocked:?}"
        );

        let part = line_with(&xml, &["<Component ", "refDes=\"U4\""]).expect("U4");
        let stated = attr(part, "Xform", "rotation").expect("a stated angle");
        let old_part = part.replace(&format!("rotation=\"{stated}\""), "rotation=\"30\"");
        assert_ne!(
            old_part, part,
            "mirrored {mirrored}: U4 no longer states 30: {part}"
        );
        let blocked = blocks_release(&read(&xml.replace(part, &old_part)), &doc, true, "s", "s");
        assert!(
            blocked.iter().any(|b| b.objects == ["U4".to_string()]),
            "mirrored {mirrored}: the old component angle is refused by reference: {blocked:?}"
        );
    }
}

/// **Fault 2 does not reach `placement.csv` or IPC-D-356.** Both state positions in the one y-up
/// frame KiCad's own position file and netlist use, the placement's angle reversed with it, so
/// neither mixes frames: U4's placement row, carried back to the board frame, rebuilds its second
/// pin on that pin's test record, and U4.1's test record rebuilds the land's corners on the
/// board.
#[test]
fn placement_and_ipc_d356_state_positions_and_angles_in_one_frame() {
    for (land, turn, mirrored) in [
        (0, 90_000, false),
        (30_000, 0, false),
        (0, 90_000, true),
        (30_000, 90_000, true),
    ] {
        let case = format!("land {land}, turn {turn}, mirrored {mirrored}");
        let doc = turned_card(land, turn, mirrored);
        let files = export(&doc, doc.revision()).expect("the two-layer delivery");
        let row: Vec<&str> = files["placement.csv"]
            .lines()
            .find(|l| l.starts_with("\"U4\","))
            .expect("U4 is placed")
            .split(',')
            .collect();
        // Back to the board frame: y reversed, and the turn with it.
        let (x, y) = (nm(row[2]) as f64, -nm(row[3]) as f64);
        let degrees: f64 = -row[4].parse::<f64>().expect("degrees");
        let back = row[5] == "Bottom";
        assert_eq!(back, mirrored, "{case}: the side column");
        let v = rotate([0., if back { -3_000_000. } else { 3_000_000. }], degrees);
        let pin2 = [x + v[0], y + v[1]];

        let netlist = &files["netlist.d356"];
        let record = |pin: &str| {
            netlist
                .lines()
                .find(|l| l.len() > 71 && &l[20..26] == "U4    " && l[27..31].trim_end() == pin)
                .unwrap_or_else(|| panic!("{case}: a test record for U4-{pin}:\n{netlist}"))
                .to_owned()
        };
        let um = |s: &str| s.parse::<i64>().expect("micrometres") as f64 * 1000.;
        let r2 = record("2");
        let tested = [um(&r2[42..49]), -um(&r2[50..57])];
        assert!(
            near(pin2, tested),
            "{case}: placement {pin2:?}, test record {tested:?}"
        );

        let r1 = record("1");
        let at = [um(&r1[42..49]), -um(&r1[50..57])];
        let (w, h) = (um(&r1[58..62]) / 2., um(&r1[63..67]) / 2.);
        let turn_deg: f64 = r1[68..71].parse().expect("whole degrees");
        let corners: Vec<[f64; 2]> = [[-w, -h], [w, -h], [w, h], [-w, h]]
            .into_iter()
            .map(|c| {
                let v = rotate(c, turn_deg);
                [at[0] + v[0], at[1] + v[1]]
            })
            .collect();
        let board: Vec<[f64; 2]> = doc
            .design()
            .pad_outline(Pin {
                instance: 4,
                terminal: 1,
            })
            .expect("the land")
            .into_iter()
            .map(as_f64)
            .collect();
        assert!(
            same_corners(&corners, &board),
            "{case}: the test record's corners {corners:?} are the board's {board:?}"
        );
    }
}

/// **The board's own release reads both faults without a recorded review.** `blocks_placement`
/// is what the app's release check (`board::release_blocks`) runs on every delivery: it refuses a
/// slot by pad and an angle the old exporter wrote, and passes the corrected delivery, while the
/// review, the source digest and the copper continuity stay with `blocks_release`.
#[test]
fn the_placement_review_refuses_both_faults_by_pad_without_a_recorded_review() {
    let read = |xml: &str| readback_ipc2581(xml, ReadLimits::default()).expect("readback");

    let slotted = slotted_card(30_000, true, [300_000, 100_000], false);
    let xml = export_ipc2581(&slotted, slotted.revision(), &Layers::two_sided()).expect("delivery");
    let blocked = blocks_placement(&read(&xml), &slotted);
    assert_eq!(blocked.len(), 1, "one reason, the slot: {blocked:?}");
    assert_eq!(blocked[0].objects, ["U4.1".to_string()], "named by its pad");
    assert!(blocked[0].reason.contains("IPC-D-356"), "{}", blocked[0].reason);

    let doc = turned_card(0, 30_000, true);
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
    assert_eq!(blocks_placement(&read(&xml), &doc), vec![], "the corrected delivery passes");
    let part = line_with(&xml, &["<Component ", "refDes=\"U4\""]).expect("U4");
    let stated = attr(part, "Xform", "rotation").expect("a stated angle");
    let old = part.replace(&format!("rotation=\"{stated}\""), "rotation=\"30\"");
    let blocked = blocks_placement(&read(&xml.replace(part, &old)), &doc);
    assert!(
        blocked.iter().any(|b| b.objects == ["U4".to_string()]),
        "the old component angle is refused by reference: {blocked:?}"
    );

    let doc = divider_board().expect("the accepted card");
    let xml = export_ipc2581(&doc, doc.revision(), &Layers::two_sided()).expect("delivery");
    assert_eq!(blocks_placement(&read(&xml), &doc), vec![], "a board without a slot passes");
}
