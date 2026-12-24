//! Lince's fabrication outputs against KiCad's own, for the same `.kicad_pcb`.
//!
//! Each case writes one board to a scratch directory, lets `kicad-cli` 10 export Gerber, drill,
//! IPC-D-356, the position list and IPC-2581C from it, reads the same bytes with
//! `lince_ecad::kicad::layout::design`, exports them with `lince_ecad::fabrication`, and compares
//! the two deliveries geometrically: every pad flash and its land's orientation per copper layer,
//! every drill hit and routed slot, every IPC-D-356 test record and its `R` field, every
//! placement row and every IPC-2581 pad, hole, slot and component. Nothing on the Lince side is
//! compared with Lince: KiCad is the reference.
//!
//! The comparison needs `kicad-cli` and, for the schema case, `xmllint`, so every case is ignored
//! by default and fails loudly when a tool is missing:
//! `nix develop .#ailuros-tools -c nix develop .#interface -c cargo test -p lince-ecad --test kicad_reference -- --ignored`.
//! Set `LINCE_KEEP_REFERENCE=1` to keep the scratch directories for inspection.
use lince_ecad::Document;
use lince_ecad::fabrication::{export_ipc2581, export_stack};
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::layout::{Layout, design};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Nominal position error allowed between the two deliveries, in nanometres: 0.001 mm, the
/// tolerance stage 11 states for transformed comparisons.
const NM: i64 = 1_000;
/// IPC-D-356 in KiCad's inch units resolves 0.0001 in, which is 2540 nm.
const D356_INCH: i64 = 2_540;

// ---------------------------------------------------------------- the boards

/// `electronics/divider.kicad_pcb` straight out of the reference package.
fn divider() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../institute/trails/final/ailuros/examples/Divider.ailuros");
    let file = std::fs::File::open(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
    let mut archive = zip::ZipArchive::new(file).expect("the reference package is a zip");
    let mut entry = archive
        .by_name("electronics/divider.kicad_pcb")
        .expect("the reference board");
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).expect("read the board");
    bytes
}

/// A board built to tell every convention apart, none of them symmetric: rectangular lands that
/// are not square; a footprint at 30° whose pad states no angle, so it lies unturned on the
/// board, and one whose pad states 60°, 30° inside it; a round hole with its copper offset and a
/// routed slot, both unturned and at 30°; a footprint at 90° with an offset hole under a
/// rectangular land and a second land turned 30° inside it; back-side footprints at 30°, 45°,
/// 90° and 270°, with lands turned inside them; and a footprint at 30° on each face with a
/// second land 3 mm and 2.7 mm from its origin, whose test points fall between micrometres and
/// are rounded on both sides.
const TURNED: &str = include_str!("fixtures/turned.kicad_pcb");

// ---------------------------------------------------------------- running both

/// One delivery from each side, as files by role.
struct Deliveries {
    dir: PathBuf,
    kicad: BTreeMap<&'static str, String>,
    lince: BTreeMap<String, String>,
    lince_xml: String,
    layout: Layout,
}

fn tool(program: &str, args: &[&str], dir: &Path) {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|why| {
            panic!("{program} is not runnable ({why}); run inside nix develop .#ailuros-tools")
        });
    assert!(
        out.status.success(),
        "{program} {args:?} failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

fn deliver(name: &str, board: &[u8]) -> Deliveries {
    // Tests run in parallel and two of them deliver the same board: each gets its own directory.
    static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let run = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lince-kicad-reference-{name}-{}-{run}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("kicad")).expect("a scratch directory");
    let file = format!("{name}.kicad_pcb");
    std::fs::write(dir.join(&file), board).expect("write the board");
    tool(
        "kicad-cli",
        &[
            "pcb",
            "export",
            "gerbers",
            "-o",
            "kicad/",
            "-l",
            "F.Cu,B.Cu",
            &file,
        ],
        &dir,
    );
    tool(
        "kicad-cli",
        &[
            "pcb",
            "export",
            "drill",
            "-o",
            "kicad/",
            "--format",
            "excellon",
            "--excellon-units",
            "mm",
            "--excellon-oval-format",
            "route",
            &file,
        ],
        &dir,
    );
    tool(
        "kicad-cli",
        &["pcb", "export", "ipcd356", "-o", "kicad/board.d356", &file],
        &dir,
    );
    tool(
        "kicad-cli",
        &[
            "pcb",
            "export",
            "pos",
            "-o",
            "kicad/pos.csv",
            "--format",
            "csv",
            "--units",
            "mm",
            "--side",
            "both",
            &file,
        ],
        &dir,
    );
    tool(
        "kicad-cli",
        &[
            "pcb",
            "export",
            "ipc2581",
            "-o",
            "kicad/board.xml",
            "--version",
            "C",
            "--units",
            "mm",
            &file,
        ],
        &dir,
    );
    let k = dir.join("kicad");
    let kicad = BTreeMap::from([
        ("top", read(&k.join(format!("{name}-F_Cu.gtl")))),
        ("bottom", read(&k.join(format!("{name}-B_Cu.gbl")))),
        ("drill", read(&k.join(format!("{name}.drl")))),
        ("d356", read(&k.join("board.d356"))),
        ("pos", read(&k.join("pos.csv"))),
        ("xml", read(&k.join("board.xml"))),
    ]);

    let parsed = BoardFile::parse(&file, board).expect("Lince reads the board");
    let layout = design(&parsed).expect("Lince reads the board as a design");
    let doc = Document::new(1, layout.design.clone()).expect("the design is accepted");
    let lince = export_stack(&doc, doc.revision(), &layout.layers).expect("Lince exports it");
    let lince_xml =
        export_ipc2581(&doc, doc.revision(), &layout.layers).expect("and its IPC-2581C");
    std::fs::create_dir_all(dir.join("lince")).unwrap();
    for (n, text) in &lince {
        std::fs::write(dir.join("lince").join(n), text).unwrap();
    }
    std::fs::write(dir.join("lince/board.xml"), &lince_xml).unwrap();
    Deliveries {
        dir,
        kicad,
        lince,
        lince_xml,
        layout,
    }
}

impl Drop for Deliveries {
    fn drop(&mut self) {
        if std::env::var_os("LINCE_KEEP_REFERENCE").is_none() {
            let _ = std::fs::remove_dir_all(&self.dir);
        } else {
            eprintln!("kept {}", self.dir.display());
        }
    }
}

// ---------------------------------------------------------------- readers, shared by both sides

/// Decimal millimetres to nanometres.
fn mm(text: &str) -> i64 {
    let value: f64 = text
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("not a number: {text:?}"));
    (value * 1e6).round() as i64
}

/// A land as a Gerber aperture states it: its long side, its short side and the angle of its
/// long side in thousandths of a degree, counter-clockwise, folded to half a turn (a quarter turn
/// for a square). `None` for a circle, which has no orientation.
type Orientation = Option<(i64, i64, i64)>;

fn orientation(definition: &str) -> Orientation {
    let (kind, args) = definition.split_once(',').unwrap_or((definition, ""));
    let values: Vec<f64> = args
        .split('X')
        .filter(|a| !a.is_empty())
        .map(|a| {
            a.parse()
                .unwrap_or_else(|_| panic!("aperture {definition:?}"))
        })
        .collect();
    let (w, h, angle) = match kind {
        "C" => return None,
        "R" | "O" => (values[0], values[1], 0.0),
        "RotRect" | "LINCERECT" | "LINCEOVAL" => (values[0], values[1], values[2]),
        // KiCad's own stadium: the width, then the centres of its two round ends.
        "HorizOval" => {
            let (dx, dy) = (values[3] - values[1], values[4] - values[2]);
            (
                values[0] + dx.hypot(dy),
                values[0],
                dy.atan2(dx).to_degrees(),
            )
        }
        other => panic!("aperture {other} ({definition}) is not compared by this test"),
    };
    let (long, short, angle) = if w >= h {
        (w, h, angle)
    } else {
        (h, w, angle + 90.0)
    };
    let fold = if (long - short).abs() < 1e-9 {
        90_000
    } else {
        180_000
    };
    let mdeg = ((angle * 1000.0).round() as i64).rem_euclid(fold);
    Some((
        (long * 1e6).round() as i64,
        (short * 1e6).round() as i64,
        mdeg,
    ))
}

/// Every pad flash of one copper artwork: `Reference.Pin` to its position and its land's
/// orientation. The two writers order `%TO.P` and `%TO.N` differently; both are read.
fn flashes(gerber: &str) -> BTreeMap<String, (i64, i64, Orientation)> {
    let mut apertures: BTreeMap<String, String> = BTreeMap::new();
    let mut current = String::new();
    let mut pin: Option<String> = None;
    let mut out = BTreeMap::new();
    for line in gerber.lines() {
        if let Some(def) = line.strip_prefix("%ADD").and_then(|l| l.strip_suffix("*%")) {
            let split = def.find(|c: char| !c.is_ascii_digit()).unwrap();
            apertures.insert(format!("D{}", &def[..split]), def[split..].to_owned());
        } else if let Some(p) = line
            .strip_prefix("%TO.P,")
            .and_then(|l| l.strip_suffix("*%"))
        {
            let mut parts = p.split(',');
            pin = Some(format!(
                "{}.{}",
                parts.next().unwrap(),
                parts.next().unwrap()
            ));
        } else if line == "%TD*%" {
            pin = None;
        } else if line.starts_with('D') && line.ends_with('*') && !line.contains('X') {
            let code = line.trim_end_matches('*');
            if apertures.contains_key(code) {
                current = code.to_owned();
            }
        } else if let Some(record) = line.strip_suffix("D03*")
            && let Some(name) = &pin
        {
            let (x, y) = record.strip_prefix('X').unwrap().split_once('Y').unwrap();
            let at = (x.parse::<i64>().unwrap(), y.parse::<i64>().unwrap());
            out.insert(
                name.clone(),
                (at.0, at.1, orientation(&apertures[&current])),
            );
        }
    }
    out
}

/// Drill hits as (tool, x, y) and routed slots as (tool, ends), in nanometres.
type Drilled = (BTreeSet<(i64, i64, i64)>, BTreeSet<(i64, [(i64, i64); 2])>);

/// A drill file's hits and routed slots by tool diameter, in nanometres. KiCad writes
/// `X30.0Y-5.0`, Lince `X30.000000Y-5.000000`; both are read as numbers.
fn drills(text: &str) -> Drilled {
    let mut tools: BTreeMap<String, i64> = BTreeMap::new();
    let mut tool = 0;
    let mut hits = BTreeSet::new();
    let mut slots = BTreeSet::new();
    let mut start: Option<(i64, i64)> = None;
    let xy = |s: &str| {
        let (x, y) = s.strip_prefix('X').unwrap().split_once('Y').unwrap();
        (mm(x), mm(y))
    };
    let mut routing = false;
    for line in text.lines() {
        if line.starts_with(';') {
            continue;
        }
        if let Some((t, c)) = line.split_once('C')
            && t.starts_with('T')
            && !t.contains('X')
        {
            tools.insert(t.to_owned(), mm(c));
        } else if line.starts_with('T') {
            tool = tools[line];
        } else if let Some(p) = line.strip_prefix("G00") {
            start = Some(xy(p));
            routing = true;
        } else if let Some(p) = line.strip_prefix("G01") {
            let (a, b) = (start.expect("a rout start"), xy(p));
            slots.insert((tool, if a <= b { [a, b] } else { [b, a] }));
        } else if line == "G05" {
            routing = false;
        } else if line.starts_with('X') && !routing {
            let (x, y) = xy(line);
            hits.insert((tool, x, y));
        }
    }
    (hits, slots)
}

/// One IPC-D-356 test record: its position in nanometres, its access code, its `R` field and
/// whether it states a hole.
#[derive(Debug)]
struct TestPoint {
    at: (i64, i64),
    access: String,
    rotation: i64,
    drilled: bool,
}

fn test_points(text: &str) -> BTreeMap<String, TestPoint> {
    let unit = if text.contains("UNITS CUST 0") {
        D356_INCH
    } else {
        assert!(text.contains("UNITS CUST 1"), "a unit IPC-D-356 states");
        1_000
    };
    let mut out = BTreeMap::new();
    for line in text
        .lines()
        .filter(|l| l.starts_with("317") || l.starts_with("327"))
    {
        let reference = line[20..26].trim().to_owned();
        if reference == "VIA" {
            continue;
        }
        let pin = line[27..31].trim().to_owned();
        let tail = &line[32..];
        let a = tail
            .char_indices()
            .find(|(k, c)| *c == 'A' && tail[k + 1..].starts_with('0'))
            .map(|(k, _)| k)
            .expect("an access field");
        let fields = &tail[a..];
        let access = fields[..3].to_owned();
        let x: i64 = fields[4..11].parse().expect("an x field");
        let y: i64 = fields[12..19].parse().expect("a y field");
        let r = fields.find('R').expect("an R field");
        let rotation: i64 = fields[r + 1..r + 4].parse().expect("an R value");
        out.insert(
            format!("{reference}.{pin}"),
            TestPoint {
                at: (x * unit, y * unit),
                access,
                rotation,
                drilled: tail[..a].contains('D'),
            },
        );
    }
    out
}

/// A placement list row: position in nanometres, turn in thousandths of a degree, face.
fn placements(text: &str, lince: bool) -> BTreeMap<String, (i64, i64, i64, String)> {
    text.lines()
        .skip(1)
        .map(|line| {
            let cells: Vec<String> = line
                .split(',')
                .map(|c| c.trim_matches('"').to_owned())
                .collect();
            let (x, y, r, side) = if lince {
                (&cells[2], &cells[3], &cells[4], cells[5].to_lowercase())
            } else {
                (&cells[3], &cells[4], &cells[5], cells[6].to_lowercase())
            };
            (
                cells[0].clone(),
                (mm(x), mm(y), (mm(r) / 1000).rem_euclid(360_000), side),
            )
        })
        .collect()
}

/// A minimal element reader for the two IPC-2581 documents: every element with its attributes
/// and the path of element names above it. Enough to find pads, holes and components; the
/// schema case validates the whole document properly.
#[derive(Debug, Clone)]
struct Element {
    name: String,
    attrs: BTreeMap<String, String>,
    path: Vec<String>,
    /// Attributes of every ancestor, innermost last.
    above: Vec<BTreeMap<String, String>>,
}

fn elements(xml: &str) -> Vec<Element> {
    let mut out = Vec::new();
    let mut stack: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        let close = rest[open..].find('>').expect("a closed tag") + open;
        let tag = &rest[open + 1..close];
        rest = &rest[close + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let top = stack.pop().expect("a balanced document");
            assert_eq!(top.0, name.trim());
            continue;
        }
        let empty = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let name = tag.split_whitespace().next().unwrap().to_owned();
        let mut attrs = BTreeMap::new();
        let mut text = &tag[name.len()..];
        while let Some(eq) = text.find("=\"") {
            let key = text[..eq].trim().to_owned();
            let end = text[eq + 2..].find('"').unwrap() + eq + 2;
            attrs.insert(key, text[eq + 2..end].replace("&amp;", "&"));
            text = &text[end + 1..];
        }
        out.push(Element {
            name: name.clone(),
            attrs: attrs.clone(),
            path: stack.iter().map(|(n, _)| n.clone()).collect(),
            above: stack.iter().map(|(_, a)| a.clone()).collect(),
        });
        if !empty {
            stack.push((name, attrs));
        }
    }
    out
}

/// What one IPC-2581 document states, keyed so the two can be compared.
#[derive(Debug, Default)]
struct Ipc2581 {
    /// `(layer, Reference.Pin)` to the pad's location.
    pads: BTreeMap<(String, String), (i64, i64)>,
    /// Hole centres and diameters, plated or via, component holes and vias alike.
    holes: BTreeSet<(i64, i64, i64)>,
    /// Slot centres with their long and short sides.
    slots: BTreeSet<(i64, i64, i64, i64)>,
    /// Reference to location, stated rotation and mirror.
    components: BTreeMap<String, (i64, i64, i64, bool)>,
}

fn ipc2581(xml: &str) -> Ipc2581 {
    let all = elements(xml);
    let mut out = Ipc2581::default();
    for (k, e) in all.iter().enumerate() {
        let layer = || {
            e.path
                .iter()
                .zip(&e.above)
                .rev()
                .find(|(n, _)| n.as_str() == "LayerFeature")
                .map(|(_, a)| a["layerRef"].clone())
        };
        let next = |name: &str| {
            all[k + 1..]
                .iter()
                .find(|n| n.name == name && n.path.len() > e.path.len())
        };
        match e.name.as_str() {
            "Pad" if e.path.last().map(String::as_str) == Some("Set") => {
                let at = next("Location").expect("a pad location");
                // A pad's own children follow it until the next element at its depth.
                let mine: Vec<&Element> = all[k + 1..]
                    .iter()
                    .take_while(|n| n.path.len() > e.path.len())
                    .collect();
                let on = layer().unwrap();
                if let Some(pin) = mine.iter().find(|n| n.name == "PinRef")
                    && on.ends_with(".Cu")
                {
                    out.pads.insert(
                        (
                            on,
                            format!("{}.{}", pin.attrs["componentRef"], pin.attrs["pin"]),
                        ),
                        (mm(&at.attrs["x"]), mm(&at.attrs["y"])),
                    );
                }
            }
            "Hole" => {
                out.holes.insert((
                    mm(&e.attrs["x"]),
                    mm(&e.attrs["y"]),
                    mm(&e.attrs["diameter"]),
                ));
            }
            "SlotCavity" => {
                let at = next("Location").expect("a slot location");
                let oval = next("Oval").expect("a slot oval");
                let (w, h) = (mm(&oval.attrs["width"]), mm(&oval.attrs["height"]));
                out.slots
                    .insert((mm(&at.attrs["x"]), mm(&at.attrs["y"]), w.max(h), w.min(h)));
            }
            "Component" => {
                let mine: Vec<&Element> = all[k + 1..]
                    .iter()
                    .take_while(|n| n.path.len() > e.path.len())
                    .collect();
                let at = mine
                    .iter()
                    .find(|n| n.name == "Location")
                    .expect("a location");
                let (rotation, mirror) = mine
                    .iter()
                    .find(|n| n.name == "Xform")
                    .map(|x| {
                        (
                            x.attrs
                                .get("rotation")
                                .map_or(0, |r| (mm(r) / 1000).rem_euclid(360_000)),
                            x.attrs.get("mirror").is_some_and(|m| m == "true"),
                        )
                    })
                    .unwrap_or((0, false));
                out.components.insert(
                    e.attrs["refDes"].clone(),
                    (mm(&at.attrs["x"]), mm(&at.attrs["y"]), rotation, mirror),
                );
            }
            _ => (),
        }
    }
    out
}

fn near(a: (i64, i64), b: (i64, i64), tolerance: i64) -> bool {
    (a.0 - b.0).abs() <= tolerance && (a.1 - b.1).abs() <= tolerance
}

/// Pair two sets of points within `tolerance`, each used once.
fn same_points<T: std::fmt::Debug + Copy>(
    what: &str,
    kicad: &[(T, (i64, i64))],
    lince: &[(T, (i64, i64))],
    tolerance: i64,
    same: impl Fn(T, T) -> bool,
) {
    assert_eq!(
        kicad.len(),
        lince.len(),
        "{what}: KiCad {kicad:?}, Lince {lince:?}"
    );
    let mut left: Vec<_> = lince.to_vec();
    for (key, at) in kicad {
        let found = left
            .iter()
            .position(|(k, p)| same(*key, *k) && near(*at, *p, tolerance))
            .unwrap_or_else(|| {
                panic!("{what}: KiCad's {key:?} at {at:?} has no Lince match in {left:?}")
            });
        left.remove(found);
    }
}

// ---------------------------------------------------------------- the comparison

/// Compare the two deliveries of one board. `contradicted` names the pads whose IPC-2581
/// `Location` KiCad states somewhere its own copper artwork does not put them (see below).
fn compare(name: &str, board: &[u8], contradicted: &[&str]) {
    let d = deliver(name, board);
    let kicad_flashes: BTreeMap<&str, _> = [("F.Cu", "top"), ("B.Cu", "bottom")]
        .into_iter()
        .map(|(layer, side)| (layer, flashes(&d.kicad[side])))
        .collect();

    // Gerber: every pad flash per copper layer, its position and its land's orientation.
    for (kicad, lince) in [("top", "top.gbr"), ("bottom", "bottom.gbr")] {
        let k = flashes(&d.kicad[kicad]);
        let l = flashes(&d.lince[lince]);
        assert_eq!(
            k.keys().collect::<Vec<_>>(),
            l.keys().collect::<Vec<_>>(),
            "{name} {kicad}: the same pads are flashed"
        );
        for (pin, (x, y, o)) in &k {
            let (lx, ly, lo) = &l[pin];
            assert!(
                near((*x, *y), (*lx, *ly), NM),
                "{name} {kicad} {pin}: KiCad flashes it at ({x}, {y}) nm, Lince at ({lx}, {ly}) nm"
            );
            match (o, lo) {
                (None, None) => (),
                (Some(a), Some(b)) => assert!(
                    (a.0 - b.0).abs() <= NM
                        && (a.1 - b.1).abs() <= NM
                        && ((a.2 - b.2).abs() <= 1 || (a.2 - b.2).abs() >= 179_999),
                    "{name} {kicad} {pin}: KiCad's land is {a:?}, Lince's {b:?} (long, short, mdeg)"
                ),
                _ => panic!("{name} {kicad} {pin}: KiCad's aperture {o:?}, Lince's {lo:?}"),
            }
        }
    }

    // Drill: every hit and every routed slot.
    let (khits, kslots) = drills(&d.kicad["drill"]);
    let (lhits, lslots) = drills(&d.lince["plated.xnc"]);
    let as_points = |s: &BTreeSet<(i64, i64, i64)>| {
        s.iter().map(|(t, x, y)| (*t, (*x, *y))).collect::<Vec<_>>()
    };
    same_points(
        &format!("{name} drill hits"),
        &as_points(&khits),
        &as_points(&lhits),
        NM,
        |a, b| a == b,
    );
    assert_eq!(
        kslots.len(),
        lslots.len(),
        "{name}: routed slots {kslots:?} vs {lslots:?}"
    );
    for (tool, [a, b]) in &kslots {
        assert!(
            lslots
                .iter()
                .any(|(t, [c, e])| t == tool && near(*a, *c, NM) && near(*b, *e, NM)),
            "{name}: KiCad's slot {a:?}–{b:?} with tool {tool} nm is not routed by Lince: {lslots:?}"
        );
    }

    // IPC-D-356: every component test record, its position, access and R field.
    let k = test_points(&d.kicad["d356"]);
    let l = test_points(&d.lince["netlist.d356"]);
    assert_eq!(
        k.keys().collect::<Vec<_>>(),
        l.keys().collect::<Vec<_>>(),
        "{name}: the same test records"
    );
    for (pin, kp) in &k {
        let lp = &l[pin];
        assert!(
            near(kp.at, lp.at, D356_INCH),
            "{name} IPC-D-356 {pin}: KiCad at {:?} nm, Lince at {:?} nm",
            kp.at,
            lp.at
        );
        assert_eq!(kp.access, lp.access, "{name} IPC-D-356 {pin}: access");
        assert_eq!(
            kp.rotation, lp.rotation,
            "{name} IPC-D-356 {pin}: the R field"
        );
        assert_eq!(
            kp.drilled, lp.drilled,
            "{name} IPC-D-356 {pin}: a hole is stated"
        );
    }

    // Placement list.
    let k = placements(&d.kicad["pos"], false);
    let l = placements(&d.lince["placement.csv"], true);
    assert_eq!(
        k.keys().collect::<Vec<_>>(),
        l.keys().collect::<Vec<_>>(),
        "{name}: the same rows"
    );
    for (reference, (x, y, r, side)) in &k {
        let (lx, ly, lr, lside) = &l[reference];
        assert!(
            near((*x, *y), (*lx, *ly), NM),
            "{name} {reference}: position"
        );
        assert_eq!(r, lr, "{name} {reference}: rotation");
        assert_eq!(side, lside, "{name} {reference}: side");
    }

    // IPC-2581C: pads per layer, holes, slots and component locations.
    let k = ipc2581(&d.kicad["xml"]);
    let l = ipc2581(&d.lince_xml);
    assert_eq!(
        k.pads.keys().collect::<Vec<_>>(),
        l.pads.keys().collect::<Vec<_>>(),
        "{name}: IPC-2581 pads by layer"
    );
    // KiCad 10.0.3 writes a pad whose drill offset turns with it at the pad's position plus the
    // offset unturned (D1.1 at (10.5, -20) while its Gerber flashes the same copper at
    // (10, -19.5)): its IPC-2581 contradicts its own artwork there. Where it does, the reference
    // is KiCad's artwork, and every such pad is named, so no other disagreement passes.
    let mut contradictions = BTreeSet::new();
    for (key, at) in &k.pads {
        let flash = kicad_flashes
            .get(key.0.as_str())
            .and_then(|f| f.get(&key.1))
            .map(|(x, y, _)| (*x, *y));
        let reference = match flash {
            Some(flash) if !near(*at, flash, NM) => {
                contradictions.insert(key.1.as_str());
                flash
            }
            _ => *at,
        };
        assert!(
            near(reference, l.pads[key], NM),
            "{name} IPC-2581 pad {key:?}: KiCad {reference:?}, Lince {:?}",
            l.pads[key]
        );
    }
    assert_eq!(
        contradictions,
        contradicted.iter().copied().collect(),
        "{name}: the pads whose IPC-2581 location KiCad's own artwork contradicts"
    );
    let points = |s: &BTreeSet<(i64, i64, i64)>| {
        s.iter().map(|(x, y, d)| (*d, (*x, *y))).collect::<Vec<_>>()
    };
    same_points(
        &format!("{name} IPC-2581 holes"),
        &points(&k.holes),
        &points(&l.holes),
        NM,
        |a, b| (a - b).abs() <= NM,
    );
    let slots = |s: &BTreeSet<(i64, i64, i64, i64)>| {
        s.iter()
            .map(|(x, y, w, h)| ((*w, *h), (*x, *y)))
            .collect::<Vec<_>>()
    };
    same_points(
        &format!("{name} IPC-2581 slots"),
        &slots(&k.slots),
        &slots(&l.slots),
        NM,
        |a, b| a == b,
    );
    assert_eq!(
        k.components.keys().collect::<Vec<_>>(),
        l.components.keys().collect::<Vec<_>>(),
        "{name}: IPC-2581 components"
    );
    for (reference, (x, y, r, mirror)) in &k.components {
        let (lx, ly, lr, lmirror) = l.components[reference];
        assert!(
            near((*x, *y), (lx, ly), NM),
            "{name} IPC-2581 {reference}: location"
        );
        assert_eq!(*mirror, lmirror, "{name} IPC-2581 {reference}: mirror");
        if *mirror {
            // A known divergence, kept on purpose. KiCad 10.0.3 states the angle it stores with
            // `mirror="true"`, which places the pins only if y is reflected before the turn.
            // IPC-2581C section 3.3 orders the transform rotate, then mirror x, and Lince follows
            // the standard, so the same part is 180° minus KiCad's angle here. The pads both
            // documents deliver for it are compared above and agree; only this angle differs,
            // and it differs exactly so on every mirrored part of both boards.
            assert_eq!(
                lr,
                (180_000 - r).rem_euclid(360_000),
                "{name} IPC-2581 {reference}: mirrored turn"
            );
        } else {
            assert_eq!(*r, lr, "{name} IPC-2581 {reference}: turn");
        }
    }
    // And the frame itself, stated once and plainly: KiCad's board y runs down, every delivery's
    // runs up.
    assert!(
        d.layout
            .design
            .instances
            .values()
            .all(|i| i.board_at[1] > 0)
    );
    assert!(k.components.values().all(|c| c.1 < 0) && l.components.values().all(|c| c.1 < 0));
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn the_divider_is_delivered_where_kicad_delivers_it() {
    compare("divider", &divider(), &[]);
}

#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn turned_offset_and_back_side_lands_are_delivered_where_kicad_delivers_them() {
    compare("turned", TURNED.as_bytes(), &["D1.1", "H1.1"]);
}

/// The published schema, at `LINCE_IPC2581_XSD`. `nix develop .#ailuros-tools` sets it to the
/// copy KiCad keeps for its own tests (`qa/data/pcbnew/ipc2581/IPC-2581C.xsd`), fetched at a
/// pinned commit and checked by hash; the third-party file is not kept in this repository.
fn schema() -> PathBuf {
    let path = PathBuf::from(
        std::env::var_os("LINCE_IPC2581_XSD")
            .expect("LINCE_IPC2581_XSD is not set; run inside nix develop .#ailuros-tools"),
    );
    assert!(
        path.is_file(),
        "the IPC-2581C schema is not at {}",
        path.display()
    );
    path
}

fn validates(dir: &Path, file: &str) {
    let out = Command::new("xmllint")
        .args(["--noout", "--schema"])
        .arg(schema())
        .arg(file)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|why| {
            panic!("xmllint is not runnable ({why}); run inside nix develop .#ailuros-tools")
        });
    assert!(
        out.status.success(),
        "{file} does not validate: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Every IPC-2581C document Lince writes validates against the published schema: the divider
/// card, the turned board with its offset holes and routed slot, and KiCad's own export of each,
/// which proves the validation itself.
#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn every_ipc2581_delivery_validates_against_the_published_schema() {
    for (name, board) in [
        ("divider", divider()),
        ("turned", TURNED.as_bytes().to_vec()),
    ] {
        let d = deliver(name, &board);
        validates(&d.dir, "kicad/board.xml");
        validates(&d.dir, "lince/board.xml");
    }
    // The hand-built card, with its regions and tracks on both faces.
    let dir = std::env::temp_dir().join(format!("lince-ipc2581-schema-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let card = lince_ecad::prototype::divider_board().unwrap();
    let xml = export_ipc2581(
        &card,
        card.revision(),
        &lince_ecad::routing::Layers::two_sided(),
    )
    .unwrap();
    std::fs::write(dir.join("card.xml"), xml).unwrap();
    validates(&dir, "card.xml");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- a library part

/// The Record's J1 footprint and symbol, the bytes `library::import` reads in `local_part`.
const J1_FOOTPRINT: &str = include_str!("fixtures/J1_Test.kicad_mod");
const J1_SYMBOL: &str = include_str!("fixtures/J1_Test.kicad_sym");

/// Every flash of one artwork, with or without a pad attribute: its position in nanometres and
/// the aperture it is flashed with, as the file defines it.
fn lands(gerber: &str) -> BTreeSet<(i64, i64, String)> {
    let mut apertures: BTreeMap<String, String> = BTreeMap::new();
    let mut current = String::new();
    let mut out = BTreeSet::new();
    for line in gerber.lines() {
        if let Some(def) = line.strip_prefix("%ADD").and_then(|l| l.strip_suffix("*%")) {
            let split = def.find(|c: char| !c.is_ascii_digit()).unwrap();
            apertures.insert(format!("D{}", &def[..split]), def[split..].to_owned());
        } else if line.starts_with('D') && line.ends_with('*') && !line.contains('X') {
            current = line.trim_end_matches('*').to_owned();
        } else if let Some(record) = line.strip_suffix("D03*") {
            let (x, y) = record.strip_prefix('X').unwrap().split_once('Y').unwrap();
            out.insert((
                x.parse().unwrap(),
                y.parse().unwrap(),
                apertures[&current].clone(),
            ));
        }
    }
    out
}

/// The aperture KiCad flashes for a land J1 uses, in its own notation.
fn kicad_aperture(land: &lince_ecad::Land) -> String {
    let mm = |nm: i64| nm as f64 / 1e6;
    match land {
        lince_ecad::Land::Rect { size: [w, h] } => format!("R,{:.6}X{:.6}", mm(*w), mm(*h)),
        lince_ecad::Land::Circle { diameter } => format!("C,{:.6}", mm(*diameter)),
        other => panic!("J1 has no {other:?} land"),
    }
}

/// Whether a layer list names `layer`, directly or by KiCad's `*.` wildcard.
fn names(list: &[String], layer: &str) -> bool {
    list.iter().any(|n| {
        n == layer
            || n.strip_prefix('*')
                .is_some_and(|suffix| layer.ends_with(suffix))
    })
}

/// J1 as `local_part` authors it in **New component**: three passive pins, a square first pad
/// and two round pads on 2.54 mm, 1.8 mm lands and 1 mm drills on a measured body. The
/// footprint text is the one the editor accepts into the project library.
fn authored_j1() -> String {
    use lince_ecad::kicad::component::ComponentDraft;
    let mut j1 = ComponentDraft::new("J1_Test", "J").expect("a plain name and prefix");
    j1.draw_body("5.08", "10.16").expect("room for three left pins");
    for (number, name) in [("1", "VIN"), ("2", "SENSE"), ("3", "RET")] {
        j1.add_pin(number, name, "passive", "left").expect("a pin");
    }
    j1.add_pad("1", "thru_hole", "rect", "0", "0", "1.8", "1.8", "1")
        .expect("square first pad");
    for (number, y) in [("2", "2.54"), ("3", "5.08")] {
        j1.add_pad(number, "thru_hole", "circle", "0", y, "1.8", "1.8", "1")
            .expect("round pad");
    }
    j1.measure_outline("2.54", "7.62", "0", "2.54")
        .expect("the measured body");
    assert_eq!(j1.findings(), Vec::<String>::new(), "the draft is accepted");
    j1.footprint_text()
}

/// `local_part`'s J1, read back by KiCad itself. The footprint J1 is authored as in **New
/// component** is placed, unchanged, at (20, 10) mm on an empty board, and KiCad's own Gerber,
/// drill and IPC-D-356 for it must state every pad number at the centre, with the shape, size,
/// layer set and drill that `library::import` gave the terminal. The authored terminals are
/// first checked against the Record's own `J1_Test.kicad_mod`, line for line.
#[test]
#[ignore = "needs nix develop .#ailuros-tools"]
fn j1_reads_back_in_kicad_as_lince_imports_it() {
    use lince_ecad::library::{Manifest, Mapping, import};
    use lince_ecad::{Hole, Role, Side};
    let manifest = Manifest {
        library: "Ailuros".into(),
        revision: "1".into(),
        symbol: "J1_Test".into(),
        footprint: "J1_Test".into(),
        license: "CC-BY-4.0".into(),
        mappings: (1..=3)
            .map(|n: u64| {
                let n_text = n.to_string();
                Mapping::one_to_one(n, &n_text, &n_text, Role::Passive, true, None)
            })
            .collect(),
    };
    let authored = authored_j1();
    let part = import(&manifest, J1_SYMBOL, &authored).expect("the authored J1 imports");
    assert_eq!(part.terminals.len(), 3);
    let record = import(&manifest, J1_SYMBOL, J1_FOOTPRINT).expect("the Record's J1 imports");
    let lines = |p: &lince_ecad::Part| {
        p.terminals
            .values()
            .map(lince_ecad::kicad::component::terminal_line)
            .collect::<Vec<_>>()
    };
    assert_eq!(lines(&part), lines(&record), "the authored J1 is the Record's");

    let placed = authored
        .replacen(
            "(footprint \"J1_Test\"",
            "(footprint \"Ailuros:J1_Test\" (at 20 10)",
            1,
        )
        .replace("\"REF**\"", "\"J1\"");
    let board = format!(
        "(kicad_pcb (version 20260206) (generator \"lince\")
  (general (thickness 1.6)) (paper \"A4\")
  (layers
    (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (13 \"F.Paste\" user) (15 \"B.Paste\" user)
    (5 \"F.SilkS\" user) (7 \"B.SilkS\" user) (1 \"F.Mask\" user) (3 \"B.Mask\" user)
    (25 \"Edge.Cuts\" user) (35 \"F.Fab\" user) (33 \"B.Fab\" user))
  (setup (pad_to_mask_clearance 0))
{placed}
  (gr_rect (start 0 0) (end 40 25) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\")))
"
    );
    let dir = std::env::temp_dir().join(format!("lince-kicad-reference-j1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("kicad")).expect("a scratch directory");
    std::fs::write(dir.join("j1.kicad_pcb"), board).expect("write the board");
    for args in [
        &[
            "pcb",
            "export",
            "gerbers",
            "-o",
            "kicad/",
            "-l",
            "F.Cu,B.Cu,F.Mask,B.Mask",
            "j1.kicad_pcb",
        ][..],
        &[
            "pcb",
            "export",
            "drill",
            "-o",
            "kicad/",
            "--format",
            "excellon",
            "--excellon-units",
            "mm",
            "j1.kicad_pcb",
        ],
        &[
            "pcb",
            "export",
            "ipcd356",
            "-o",
            "kicad/j1.d356",
            "j1.kicad_pcb",
        ],
    ] {
        tool("kicad-cli", args, &dir);
    }
    let kicad = |file: &str| read(&dir.join("kicad").join(file));

    // Where KiCad puts each terminal's land: the placement plus the offset Lince read, y up.
    let at = |t: &lince_ecad::Terminal| (20_000_000 + t.offset[0], -(10_000_000 + t.offset[1]));

    // Numbering: each pad number KiCad attributes on the front copper is the terminal's pad, at
    // the terminal's centre.
    let numbered = flashes(&kicad("j1-F_Cu.gtl"));
    assert_eq!(numbered.len(), part.terminals.len(), "{numbered:?}");
    for t in part.terminals.values() {
        let (x, y, _) = numbered
            .get(&format!("J1.{}", t.pad))
            .unwrap_or_else(|| panic!("KiCad numbers no pad {}", t.pad));
        assert_eq!((*x, *y), at(t), "pad {} centre", t.pad);
    }
    // Shape, size and layer set: every flash of each layer is exactly the lands whose layer set
    // names it, each with the aperture its shape and size give.
    for (file, layer) in [
        ("j1-F_Cu.gtl", "F.Cu"),
        ("j1-B_Cu.gbl", "B.Cu"),
        ("j1-F_Mask.gts", "F.Mask"),
        ("j1-B_Mask.gbs", "B.Mask"),
    ] {
        let expected: BTreeSet<(i64, i64, String)> = part
            .terminals
            .values()
            .filter(|t| {
                let set = t.layers();
                names(&set.copper, layer) || names(&set.mask, layer)
            })
            .map(|t| {
                let (x, y) = at(t);
                (x, y, kicad_aperture(&t.land()))
            })
            .collect();
        assert_eq!(
            expected.len(),
            3,
            "J1 is through hole: every land on {layer}"
        );
        assert_eq!(lands(&kicad(file)), expected, "{layer}");
    }
    // Drills: one round hit per terminal, of the diameter Lince read, and no slot.
    let (hits, slots) = drills(&kicad("j1.drl"));
    let expected: BTreeSet<(i64, i64, i64)> = part
        .terminals
        .values()
        .map(|t| {
            let Hole::Round { diameter } = t.hole() else {
                panic!("pad {} has a round hole", t.pad)
            };
            let (x, y) = at(t);
            (diameter, x, y)
        })
        .collect();
    assert_eq!(hits, expected);
    assert!(slots.is_empty());
    // And KiCad's test records: drilled, reachable from both faces, at the same centres.
    let points = test_points(&kicad("j1.d356"));
    for t in part.terminals.values() {
        let p = &points[&format!("J1.{}", t.pad)];
        assert!(p.drilled && t.hole().through(), "pad {} is drilled", t.pad);
        assert_eq!(t.side, Side::Both);
        assert_eq!(p.access, "A00", "pad {} reaches both faces", t.pad);
        assert!(near(p.at, at(t), D356_INCH / 2), "pad {} test point", t.pad);
    }
    if std::env::var_os("LINCE_KEEP_REFERENCE").is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}
