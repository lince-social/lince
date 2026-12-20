//! Bounded fabrication export. The common frame is the board's unmirrored top view with y up.
//! All artworks and plated drills share the source origin. Refuse unsupported IPC field sizes.
//!
//! **One frame, y up.** The board frame is KiCad's: x right and y down, as
//! [`crate::kicad::layout`] reads it. Every format this profile writes states the board with y
//! up instead, so a board point (x, y) is written at (x, −y), and every angle is reversed with
//! it ([`export_turn`]): a land the board turns θ on its y-down numbers is written turned −θ,
//! counter-clockwise as the board is seen from above. `kicad-cli` 10.0.3 writes the same board
//! the same way in all five of its formats: the divider's J1.1 at (10, 5) mm is
//! `X10000000Y-5000000` in its Gerber, `X10.0Y-5.0` in its drill file, `Y-001969` in its
//! IPC-D-356, `-5.000000` in its position file and `y="-5.0"` in its IPC-2581 document. The one
//! exception is the IPC-D-356A `R` field, which KiCad states clockwise: a pad turned 30°
//! counter-clockwise is `R330` there, and so it is here.
//!
//! IPC-D-356A states a test point to 1 µm. A point between micrometres, which any land off the
//! origin of a part turned 30° gives, is rounded to the nearest one, as KiCad rounds its own to
//! 0.0001 in. The export is refused only where rounding would change what a record says: a point
//! carried off the land it tests, or two distinct points stated as one. Every other length this
//! profile states in that file, and every placement, must still be whole micrometres.
//!
//! [`export`] is the two-layer case and keeps the legacy file set exactly. [`export_stack`] takes
//! an ordered [`Layers`] stack and emits one Gerber X2 artwork per copper layer with its job
//! file; [`export_ipc2581`] delivers the same parts, holes and stack as one IPC-2581 revision C
//! document. A shape or process this profile cannot carry is named at its source object rather
//! than approximated.
//!
//! A mirrored placement sits on the back of the board, so every face this profile writes is the
//! face the land actually reaches: the package's layer set is flipped before its copper span, its
//! mask opening and its test access are taken from it. That is the one rule `crate::pad_side` and
//! [`crate::routing`] already read, spelled once here as `placed_layers`.
//!
//! A terminal is one function, not one land. Every package contact it joins, a repeated ground
//! or an exposed thermal pad as much as its first pad, is delivered in every format: its own
//! land, aperture, mask opening, hole and test record, on the terminal's net, from its own layer
//! set and its own turn. The first contact keeps the terminal's symbol pin as its name, which is
//! what a terminal of one contact has always been delivered as, byte for byte; each further
//! contact follows it, in the order the part states them, named by its own package pad. Two
//! contacts of one occurrence that would be stated under one name refuse the export by name.
//!
//! Every angle this profile states about a land is the angle that land has **on the board**, not
//! the one it has inside its own footprint: the placement's turn with the land's own, the land's
//! own reversed where the package is mirrored. That rule is `land_rotation`, written once and
//! read by every artwork, by the IPC-D-356 `R` field and by the `Xform` of each IPC-2581 pad. A
//! land's IPC-2581 primitive (`RectCenter` `width` by `height`, and so on) and its IPC-D-356
//! `X`/`Y` extent fields stay the land's own axis-aligned size, because the stated rotation is
//! what turns them. Every format states
//! positions and angles in the one y-up frame above, and a mirrored part in the IPC-2581
//! document takes that standard's own mirror rule (`ipc2581_placement_turn`).
//!
//! A slotted hole is a slot in every format that can state one, placed by
//! [`crate::placed_slot`]: the slot's offset, length and direction turned with its part and
//! reflected on the back. The drill file routes it. XNC, the subset of IPC-NC-349 this file
//! follows (Ucamco, "XNC: The PCB CAD to CAM Exchange NC format", rev. 2019.02.16, sections 2.3,
//! 2.5, 3.7 and 3.10 to 3.12), makes a slot by stroking the tool of the slot's width along its
//! centre line: `G00` to one end, `M15` tool down, `G01` to the other end, `M16` tool up. It has
//! no `G85` drilled slot, so none is written. The IPC-2581 document states the slot as the
//! schema's `SlotCavity` with an `Oval`. IPC-D-356A cannot state one: its test record has a
//! single hole field, a diameter at the land's own point, so the record keeps the slot's narrow
//! width and [`crate::fabrication_review::blocks_release`] refuses the board, naming the pad.
//!
//! Every land shape Gerber X2 can state is stated, and a rotation is never dropped: a land
//! either fits an axis-aligned standard aperture exactly or becomes an aperture macro that
//! carries its turn. A circle is the standard `C` aperture at any angle. A rectangle and an
//! oval are the standard `R` and `O` apertures only where the land sits on a multiple of a
//! quarter turn — both are axis-aligned by definition in Gerber — with width and height
//! swapped on the odd multiples; at any other angle they are an `%AM` aperture macro, one
//! centre line (primitive 21) for the rectangle and that centre line with the two end circles
//! (primitive 1) for the oval. A rounded rectangle is an `%AM` of two centre lines and four
//! corner circles, instantiated with its width, height, corner radius and board orientation;
//! where its radius degenerates it is written as the exact rectangle or stadium instead, which
//! takes the same quarter-turn decision. An outlined land is its own `%AM` with an outline
//! primitive (4) whose vertex list closes. A filled copper region is `G36` … `G37` with its
//! contour between them, which takes no aperture at all.
use super::*;
use crate::routing::{AssemblyFrame, Layers};
use std::fmt::Write;
pub mod shop;
pub type Files = BTreeMap<String, String>;
fn mm(n: i64) -> String {
    format!("{:.6}", n as f64 / 1e6)
}
/// A board point in the y-up frame every delivered format states.
fn up(p: Point) -> Point {
    [p[0], p[1].saturating_neg()]
}
/// A board angle in that frame. Reversing an axis reverses every turn, so an angle is written
/// negated: a land turned 90° on the board's y-down numbers is written at 270°.
fn export_turn(board_mdeg: i32) -> i32 {
    board_mdeg.checked_neg().unwrap_or(0).rem_euclid(360_000)
}
/// Thousandths of a degree as plain degrees, trailing zeros trimmed.
fn deg_trim(mdeg: i32) -> String {
    let text = format!("{:.3}", f64::from(mdeg) / 1000.);
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".into()
    } else {
        trimmed.into()
    }
}
/// Millimetres with trailing zeros trimmed, as the IPC-2581 example writes them.
fn mm_trim(n: i64) -> String {
    let text = mm(n);
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".into()
    } else {
        trimmed.into()
    }
}
fn field(s: &str, max: usize) -> Result<&str> {
    if s.is_empty()
        || s.len() > max
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_+.-".contains(&c))
    {
        return Err(format!("unsupported fabrication identifier {s:?}"));
    }
    Ok(s)
}
fn micron(n: i64) -> Result<i64> {
    if n % 1000 != 0 || n.abs() > 999_999_000 {
        return Err(format!(
            "coordinate {n} nm exceeds exact IPC micrometre subset"
        ));
    }
    Ok(n / 1000)
}
/// A test point coordinate at IPC-D-356's resolution of 1 µm, rounded half away from zero, as
/// KiCad rounds its own test points to its 0.0001 in. A land the board turns to an angle that is
/// not a quarter turn rarely sits on whole micrometres, and its probe needs no finer point.
fn micron_rounded(n: i64) -> Result<i64> {
    let um = if n >= 0 {
        (n + 500) / 1000
    } else {
        -((500 - n) / 1000)
    };
    if um.abs() > 999_999 {
        return Err(format!("coordinate {n} nm exceeds the IPC-D-356 field"));
    }
    Ok(um)
}
fn csv(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
/// XML text or attribute escaping. The reader refuses entity references, so only the five
/// predefined names are ever written.
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
/// The name of the shared round-rectangle aperture macro.
const ROUND_RECT_MACRO: &str = "LINCERNDRECT";
/// The round-rectangle macro: two crossed centre lines and the four corner circles, parameterised
/// by width, height, corner radius and rotation. No unary minus appears, so every reader that
/// implements the four arithmetic operators of the macro grammar accepts it.
const ROUND_RECT_BODY: &str = concat!(
    "21,1,$1-2x$3,$2,0,0,$4*\n",
    "21,1,$1,$2-2x$3,0,0,$4*\n",
    "1,1,2x$3,$1/2-$3,$2/2-$3,$4*\n",
    "1,1,2x$3,0-$1/2+$3,$2/2-$3,$4*\n",
    "1,1,2x$3,0-$1/2+$3,0-$2/2+$3,$4*\n",
    "1,1,2x$3,$1/2-$3,0-$2/2+$3,$4*\n"
);

/// The name of the shared turned-rectangle aperture macro.
const RECT_MACRO: &str = "LINCERECT";
/// The turned rectangle: one centre line of the full width and height, centred on the flash
/// point and turned by the land's board orientation. Exact, with no approximation at all.
const RECT_BODY: &str = "21,1,$1,$2,0,0,$3*\n";
/// The name of the shared turned-oval aperture macro.
const OVAL_MACRO: &str = "LINCEOVAL";
/// The turned oval: the rectangular core between the two round ends, then the two ends as
/// circles of the narrow side, every one of them turned by the land's board orientation. The
/// long side is `$1` and the narrow side `$2`, so a tall oval is instantiated as the same
/// macro with a further quarter turn folded into `$3`. No unary minus appears, so every reader
/// that implements the four arithmetic operators of the macro grammar accepts it.
const OVAL_BODY: &str = concat!(
    "21,1,$1-$2,$2,0,0,$3*\n",
    "1,1,$2,$1/2-$2/2,0,$3*\n",
    "1,1,$2,0-$1/2+$2/2,0,$3*\n"
);

/// One Gerber aperture: the text that follows the D-code in `%ADDnn...*%`, and the aperture
/// macro that text instantiates, if it is a macro at all.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Aperture {
    definition: String,
    macro_def: Option<(String, String)>,
}
impl Aperture {
    /// A standard aperture: C, R or O, which need no macro.
    fn standard(definition: String) -> Self {
        Self {
            definition,
            macro_def: None,
        }
    }
}

/// A macro name derived from the macro's own body, so one geometry is one macro wherever it is
/// written and two different outlines never collide.
fn macro_name(prefix: &str, body: &str) -> String {
    let digest = <[u8; 32]>::from(<sha2::Sha256 as sha2::Digest>::digest(body.as_bytes()));
    let hex: String = digest[..8].iter().map(|b| format!("{b:02X}")).collect();
    format!("{prefix}{hex}")
}

/// The outline aperture macro of a closed polygon in local nanometres: primitive 4, whose
/// vertex list repeats the first point to close the contour.
fn outline_macro(vertices: &[Point]) -> String {
    let mut body = format!("4,1,{}", vertices.len());
    for p in vertices.iter().chain(vertices.first()) {
        write!(body, ",{},{}", mm(p[0]), mm(p[1])).unwrap();
    }
    body.push_str(",0*\n");
    body
}

/// Where a land's board orientation sits relative to the axes a standard Gerber aperture is
/// locked to. `Some(false)` is an even multiple of a quarter turn, which a standard aperture
/// states as written; `Some(true)` is an odd multiple, which it states with width and height
/// swapped; `None` is any other angle, which only an aperture macro can carry.
fn quarter(rotation_mdeg: i32) -> Option<bool> {
    if rotation_mdeg.rem_euclid(90_000) != 0 {
        return None;
    }
    Some(rotation_mdeg.rem_euclid(180_000) != 0)
}

/// The aperture of a rectangular land of `size` turned by `rotation_mdeg` on the board: the
/// standard `R` on a quarter turn, with the axes swapped on the odd multiples, and the shared
/// one-centre-line macro at every other angle.
fn turned_rect(size: Point, rotation_mdeg: i32) -> Aperture {
    match quarter(rotation_mdeg) {
        Some(swap) => {
            let [w, h] = if swap { [size[1], size[0]] } else { size };
            Aperture::standard(format!("R,{}X{}", mm(w), mm(h)))
        }
        None => Aperture {
            definition: format!(
                "{RECT_MACRO},{}X{}X{}",
                mm(size[0]),
                mm(size[1]),
                deg_trim(rotation_mdeg)
            ),
            macro_def: Some((RECT_MACRO.to_owned(), RECT_BODY.to_owned())),
        },
    }
}

/// The aperture of an oval land of `size` turned by `rotation_mdeg` on the board: the standard
/// `O` on a quarter turn, with the axes swapped on the odd multiples, and the shared
/// core-and-two-ends macro at every other angle. An oval whose sides are equal is a circle,
/// which `O` states exactly at any angle and which would leave the macro a degenerate core.
fn turned_oval(size: Point, rotation_mdeg: i32) -> Aperture {
    if size[0] == size[1] {
        return Aperture::standard(format!("O,{}X{}", mm(size[0]), mm(size[1])));
    }
    match quarter(rotation_mdeg) {
        Some(swap) => {
            let [w, h] = if swap { [size[1], size[0]] } else { size };
            Aperture::standard(format!("O,{}X{}", mm(w), mm(h)))
        }
        None => {
            // The macro states the long side first, so a tall oval is the same macro with the
            // quarter turn that lays it down folded into its rotation.
            let tall = size[1] > size[0];
            let (long, short) = if tall {
                (size[1], size[0])
            } else {
                (size[0], size[1])
            };
            let turn = (rotation_mdeg + if tall { 90_000 } else { 0 }).rem_euclid(360_000);
            Aperture {
                definition: format!("{OVAL_MACRO},{}X{}X{}", mm(long), mm(short), deg_trim(turn)),
                macro_def: Some((OVAL_MACRO.to_owned(), OVAL_BODY.to_owned())),
            }
        }
    }
}

/// The Gerber aperture of a land, or the reason this profile cannot carry it. `local` is the
/// land's real polygon about its own flash point, in board orientation, which is what an
/// outlined land is written from. `rotation_mdeg` is the land's orientation in the board frame.
///
/// A circle is the standard `C` aperture at any angle. A rectangle and an oval are the standard
/// `R` and `O` apertures where the land sits on a multiple of a quarter turn, which keeps their
/// exact legacy text, and an aperture macro carrying the turn at every other angle: both
/// standard apertures are axis-aligned by definition, so a turned land written as one would
/// silently lose its orientation. A rounded rectangle is the shared `%AM` macro above, except
/// where it degenerates into a rectangle (no corner radius) or a stadium (a radius of half the
/// narrow side), each of which takes that same decision. An outlined land is its own `%AM` with
/// primitive 4, built from the board polygon the placement actually gives it.
fn aperture(land: &Land, local: &[Point], rotation_mdeg: i32, pad: &str) -> Result<Aperture> {
    Ok(match land {
        Land::Circle { diameter } => Aperture::standard(format!("C,{}", mm(*diameter))),
        Land::Rect { size } => turned_rect(*size, rotation_mdeg),
        Land::Oval { size } => turned_oval(*size, rotation_mdeg),
        Land::RoundRect { size, radius } if *radius == 0 => turned_rect(*size, rotation_mdeg),
        Land::RoundRect { size, radius } if *radius * 2 == size[0].min(size[1]) => {
            turned_oval(*size, rotation_mdeg)
        }
        Land::RoundRect { size, radius } => Aperture {
            definition: format!(
                "{ROUND_RECT_MACRO},{}X{}X{}X{}",
                mm(size[0]),
                mm(size[1]),
                mm(*radius),
                deg_trim(rotation_mdeg)
            ),
            macro_def: Some((ROUND_RECT_MACRO.to_owned(), ROUND_RECT_BODY.to_owned())),
        },
        Land::Polygon { .. } => {
            if local.len() < 3 {
                return Err(format!(
                    "pad {pad} has an outlined land whose polygon does not close on the board"
                ));
            }
            let body = outline_macro(local);
            let name = macro_name("LINCEOUT", &body);
            Aperture {
                definition: name.clone(),
                macro_def: Some((name, body)),
            }
        }
    })
}
struct Artwork {
    body: String,
    tools: BTreeMap<String, usize>,
    macros: BTreeMap<String, String>,
    function: String,
}
impl Artwork {
    fn new(function: impl Into<String>) -> Self {
        Self {
            body: String::new(),
            tools: BTreeMap::new(),
            macros: BTreeMap::new(),
            function: function.into(),
        }
    }
    fn select(&mut self, definition: &str) {
        let next = self.tools.len() + 10;
        let t = *self.tools.entry(definition.to_owned()).or_insert(next);
        writeln!(self.body, "D{t}*").unwrap();
    }
    /// Registers the aperture's macro, if it has one, and selects it.
    fn apply(&mut self, aperture: &Aperture) {
        if let Some((name, body)) = &aperture.macro_def {
            self.macros.insert(name.clone(), body.clone());
        }
        self.select(&aperture.definition);
    }
    /// One coordinate record at the board point `p`, written in the y-up frame.
    fn point(&mut self, p: Point, op: &str) {
        let [x, y] = up(p);
        writeln!(self.body, "X{x}Y{y}D{op}*").unwrap();
    }
    /// A filled copper region: `G36`, the contour as one `D02` move and `D01` draws, closed back
    /// onto its first point, then `G37`. No aperture takes part in a region.
    fn region(&mut self, contour: &[Point]) {
        self.body.push_str("G36*\n");
        for (i, p) in contour.iter().enumerate() {
            self.point(*p, if i == 0 { "02" } else { "01" });
        }
        if let Some(first) = contour.first() {
            self.point(*first, "01");
        }
        self.body.push_str("G37*\n");
    }
    fn finish(self) -> String {
        let mut text = format!(
            "%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,{}*%\n%LPD*%\n",
            self.function
        );
        for (name, body) in &self.macros {
            write!(text, "%AM{name}*\n{body}%\n").unwrap();
        }
        let mut definitions: Vec<(&usize, &String)> =
            self.tools.iter().map(|(d, t)| (t, d)).collect();
        definitions.sort();
        for (t, d) in definitions {
            writeln!(text, "%ADD{t}{d}*%").unwrap();
        }
        format!("{text}G01*\n{}M02*\n", self.body)
    }
}
/// The orientation of a land in the board frame: the placement turn with the land's own, and
/// the land's own reversed where the package is reflected onto the back face.
fn land_rotation(i: &Instance, land_mdeg: i32) -> i32 {
    let total = if i.mirrored {
        i.rotation_mdeg - land_mdeg
    } else {
        i.rotation_mdeg + land_mdeg
    };
    total.rem_euclid(360_000)
}

/// The layer set one package contact's land occupies on the board: the set that contact states,
/// on the facing side where the placement is mirrored. A surface land of a mirrored package is
/// copper, mask and paste on the back, never on the front. Each contact of a terminal answers
/// from its own set, so an exposed pad that states no paste is given none.
fn placed_layers(i: &Instance, c: &Contact) -> LayerSet {
    let set = c.layers.clone();
    if i.mirrored { set.flipped() } else { set }
}

/// The copper span that land occupies on `layers`. A hole through the board reaches every copper
/// layer from either face, so a mirror leaves a through-hole land where it was.
fn pad_span(layers: &Layers, i: &Instance, c: &Contact) -> (usize, usize) {
    layers.span_of_set(&placed_layers(i, c), c.hole.through())
}

/// The name a delivery states contact `k` of terminal `t` by, after its reference. The first
/// contact keeps the terminal's symbol pin, which every single-contact terminal has always been
/// delivered as; each further contact, a repeated ground or an exposed pad, is named by its own
/// package pad, so no two records of one terminal share a name. A contact left unused by design
/// has no symbol pin: it is delivered under its own pad too, copper like any other.
pub(crate) fn contact_name<'a>(t: &'a Terminal, k: usize, c: &'a Contact) -> &'a str {
    if k == 0 && !t.pin.is_empty() { &t.pin } else { &c.pad }
}

/// The artwork file name of copper layer `index` of `count`.
fn copper_name(index: usize, count: usize, layer: &str) -> String {
    if index == 0 {
        "top.gbr".into()
    } else if index + 1 == count {
        "bottom.gbr".into()
    } else {
        format!("inner-{}-{layer}.gbr", index + 1)
    }
}
fn copper_function(index: usize, count: usize) -> String {
    let position = if index == 0 {
        "Top"
    } else if index + 1 == count {
        "Bot"
    } else {
        "Inr"
    };
    format!("Copper,L{},{position}", index + 1)
}

/// All files are returned together after revision and format admission. Callers can publish
/// atomically. This is [`export_stack`] on a two-layer board, with the legacy file set.
pub fn export(doc: &Document, revision: u64) -> Result<Files> {
    let mut files = export_stack(doc, revision, &Layers::two_sided())?;
    files.remove("job.gbrjob");
    Ok(files)
}

/// One Gerber per copper layer plus masks, profile, drill, netlist, placement, BOM, job file and
/// revision note, from one checked revision on the stack `layers`. Every package contact of every
/// terminal is delivered: its land, mask opening, hole and test record, on its own net.
pub fn export_stack(doc: &Document, revision: u64, layers: &Layers) -> Result<Files> {
    if revision != doc.revision() {
        return Err("stale fabrication revision".into());
    }
    if !(2..=64).contains(&layers.names.len()) {
        return Err("a fabrication stack is 2 to 64 copper layers".into());
    }
    let d = doc.design();
    d.validate()?;
    for coordinate in d.board.min.into_iter().chain(d.board.max) {
        micron(coordinate)?;
    }
    let count = layers.names.len();
    let bottom = layers.bottom();
    let mut cu: Vec<Artwork> = (0..count)
        .map(|i| Artwork::new(copper_function(i, count)))
        .collect();
    let mut mask = [
        Artwork::new("Soldermask,Top"),
        Artwork::new("Soldermask,Bot"),
    ];
    let mut holes: BTreeMap<i64, BTreeSet<Point>> = BTreeMap::new();
    // Routed slots by width: the two ends of each slot's centre line.
    let mut slots: BTreeMap<i64, BTreeSet<[Point; 2]>> = BTreeMap::new();
    let mut ipc = "P  CODE 00\nP  UNITS CUST 1\n".to_owned();
    // Every stated test point, by its rounded position: the exact board point it rounds from and
    // the pad it tests.
    let mut probes: BTreeMap<[i64; 2], (Point, String)> = BTreeMap::new();
    let mut placements = "reference,footprint,x_mm,y_mm,rotation_deg,side\n".to_owned();
    let mut bom = "library,version,symbol,footprint,quantity,references\n".to_owned();
    let mut quantity: BTreeMap<Id, Vec<String>> = BTreeMap::new();
    let mut refs = BTreeSet::new();
    let mut netnames = BTreeSet::new();
    for n in d.nets.values() {
        field(&n.name, 14)?;
        if n.name == "N/C" || !netnames.insert(&n.name) {
            return Err("ambiguous net name".into());
        }
    }
    for (&id, i) in &d.instances {
        let part = &d.parts[&i.part];
        for coordinate in i.board_at {
            micron(coordinate)?;
        }
        let name = field(&i.label, 6)?;
        if !refs.insert(name) {
            return Err("duplicate board reference".into());
        }
        // The y-up frame's angle, which is the angle KiCad's own position file states for both
        // faces: a back part keeps the turn KiCad stores for it.
        let turn = export_turn(i.rotation_mdeg);
        let degrees = if turn % 1000 == 0 {
            format!("{}", turn / 1000)
        } else {
            format!("{:.3}", f64::from(turn) / 1000.)
        };
        // The side column is the face the package body sits on, which is the occurrence's own
        // mirror: a land's face comes from its layer set instead, and the two agree because
        // `placed_layers` flips that set for the same mirror.
        writeln!(
            placements,
            "{},{},{},{},{},{}",
            csv(name),
            csv(&part.footprint),
            mm(i.board_at[0]),
            mm(up(i.board_at)[1]),
            degrees,
            if i.mirrored { "Bottom" } else { "Top" }
        )
        .unwrap();
        quantity.entry(i.part).or_default().push(name.into());
        // Every name this occurrence's records state: two contacts stated under one name would
        // be one land to every reader of these files.
        let mut stated_names: BTreeSet<String> = BTreeSet::new();
        for (&term, t) in &part.terminals {
            let s = d
                .select(Pin {
                    instance: id,
                    terminal: term,
                })
                .ok_or("invalid terminal")?;
            let net = s.net.map(|n| d.nets[&n].name.as_str()).unwrap_or("N/C");
            // Every package contact of the terminal is copper of its own and is delivered: the
            // first from the terminal itself, then each repeated ground or exposed pad in the
            // order the part states them, every one on the terminal's net. A terminal of one
            // contact is written exactly as it always was.
            let contacts = t.resolved_contacts();
            for (k, c) in contacts.iter().enumerate() {
                let pin_name = field(contact_name(t, k, c), 4)?;
                if !stated_names.insert(pin_name.to_owned()) {
                    return Err(format!(
                        "{name}: package contact {} would be stated as {name}.{pin_name}, a name another contact of this part already takes",
                        c.pad
                    ));
                }
                let p = crate::contact_at(i, c.offset)
                    .ok_or_else(|| format!("pad {} lies outside the board frame", c.pad))?;
                let land = c.land.clone();
                let [xd, yd] = land.extent();
                let diam = micron(land.min_extent())?;
                let drill = micron(c.hole.drill())?;
                if !(1..=9999).contains(&diam) || !(0..diam).contains(&drill) {
                    return Err("unsupported IPC pad dimensions".into());
                }
                // A slot is routed along its own centre line, wherever its offset puts it; a
                // round hole is drilled at its own centre, which a drill offset moves off the
                // land.
                let hole_at = if c.hole.through() {
                    Some(crate::contact_hole_at(i, c).ok_or_else(|| {
                        format!("pad {} has a hole outside the board frame", c.pad)
                    })?)
                } else {
                    None
                };
                if c.hole.routed() {
                    let slot = crate::contact_slot(i, c).ok_or_else(|| {
                        format!("pad {} has a slot outside the board frame", c.pad)
                    })?;
                    slots.entry(slot.width).or_default().insert(slot.ends);
                } else if let Some(at) = hole_at {
                    holes.entry(c.hole.drill()).or_default().insert(at);
                }
                // An outlined land is written from its real board polygon about the flash point,
                // so the aperture carries the placement transform the pad actually has, in the
                // artwork's y-up frame like everything else in it.
                let local: Vec<Point> = match land {
                    Land::Polygon { .. } => crate::contact_land_outline(i, c)
                        .into_iter()
                        .map(|v| up([v[0] - p[0], v[1] - p[1]]))
                        .collect(),
                    _ => Vec::new(),
                };
                let definition = aperture(
                    &land,
                    &local,
                    export_turn(land_rotation(i, c.rotation_mdeg)),
                    &c.pad,
                )?;
                let span = pad_span(layers, i, c);
                for layer in span.0..=span.1.min(bottom) {
                    let a = &mut cu[layer];
                    a.apply(&definition);
                    writeln!(a.body, "%TO.N,{net}*%\n%TO.P,{name},{pin_name}*%").unwrap();
                    a.point(p, "03");
                    a.body.push_str("%TD*%\n");
                }
                // The mask opens on the faces the land's own copper reaches, so the flip the
                // span already carries puts a mirrored land's opening on the back artwork with
                // its copper.
                for (index, face) in [(0usize, 0usize), (bottom, 1)] {
                    if span.0 <= index && index <= span.1 {
                        let m = &mut mask[face];
                        m.apply(&definition);
                        m.point(p, "03");
                    }
                }
                // Test access names the face the probe reaches, which is the land's own face
                // after the mirror: `contact_side` is `placed_layers(i, c).side()` under another
                // name.
                let access = if c.hole.through() {
                    0
                } else {
                    match crate::contact_side(i, c) {
                        Side::Top => 1,
                        Side::Bottom => 2,
                        Side::Both => 0,
                    }
                };
                // IPC-D-356A has one hole field: a diameter, at the land's own point. It has none
                // for a slot's length, direction or offset, so a slot keeps its narrow width
                // here and the release review refuses the board by pad rather than ship it as a
                // round hole.
                let hole = if drill > 0 {
                    format!("D{drill:04}P")
                } else {
                    "      ".into()
                };
                let op = if drill > 0 { "317" } else { "327" };
                // `X` and `Y` are the land's own extent and `R` turns it, clockwise as the board
                // is seen from above: KiCad 10.0.3 writes `R330` for a pad it turns 30°
                // counter-clockwise, `R270` for 90° and `R300` for a back pad at 60°. On the
                // board's y-down numbers that is the land's own orientation, `land_rotation`,
                // unreversed.
                let rotation = (land_rotation(i, c.rotation_mdeg) / 1000) as u32;
                // A round through hole is probed at its hole, which a drill offset moves off the
                // land; a surface land at its own centre. KiCad states the drilled point too. A
                // routed slot keeps the land's own point: the record cannot state a slot at all,
                // so the release review refuses the board and names the pad (see the module
                // notes).
                let exact = if c.hole.routed() {
                    p
                } else {
                    hole_at.unwrap_or(p)
                };
                let probe = up(exact);
                let stated = [micron_rounded(probe[0])?, micron_rounded(probe[1])?];
                // Rounding may move a probe by up to half a micrometre on each axis. That is
                // refused only where it changes what the record means: a point carried off the
                // land it tests, or two distinct points stated as one.
                let tested = format!("{name}.{pin_name}");
                let on_board = [stated[0] * 1000, -(stated[1] * 1000)];
                let outline = crate::contact_land_outline(i, c);
                let inside = |q| crate::routing::physical::inside(&outline, q);
                if inside(exact) && !inside(on_board) {
                    return Err(format!(
                        "pad {tested}: its IPC-D-356 test point rounds to ({}, {}) µm, off its land",
                        stated[0], stated[1]
                    ));
                }
                match probes.get(&stated) {
                    Some((other_at, other)) if *other_at != exact => {
                        return Err(format!(
                            "pads {other} and {tested}: their IPC-D-356 test points round to the same ({}, {}) µm",
                            stated[0], stated[1]
                        ));
                    }
                    Some(_) => {}
                    None => {
                        probes.insert(stated, (exact, tested));
                    }
                }
                let (xdim, ydim) = if matches!(land, Land::Circle { .. }) {
                    (diam, 0)
                } else {
                    (micron(xd)?, micron(yd)?)
                };
                writeln!(ipc,"{op}{net:<14}   {name:<6}-{pin_name:<4} {hole}A{access:02}X{:+07}Y{:+07}X{xdim:04}Y{ydim:04}R{rotation:03} S0",stated[0],stated[1]).unwrap();
            }
        }
    }
    for (id, labels) in quantity {
        let p = &d.parts[&id];
        writeln!(
            bom,
            "{},{},{},{},{},{}",
            csv(&p.library),
            csv(&p.version),
            csv(&p.symbol),
            csv(&p.footprint),
            labels.len(),
            csv(&labels.join(" "))
        )
        .unwrap();
    }
    for (&id, c) in &d.board.copper {
        for coordinate in c.at {
            micron(coordinate)?;
        }
        let net = &d.nets[&c.net].name;
        let span = layers.span_of(id, &c.shape);
        match &c.shape {
            Shape::Track { width, end, side } => {
                micron(*width)?;
                for &coordinate in end {
                    micron(coordinate)?;
                }
                let index = match side {
                    Side::Top => span.0,
                    _ => span.1.min(bottom),
                };
                let a = &mut cu[index];
                a.select(&format!("C,{}", mm(*width)));
                writeln!(a.body, "%TO.N,{net}*%").unwrap();
                a.point(c.at, "02");
                a.point(*end, "01");
                a.body.push_str("%TD*%\n");
            }
            Shape::Via { diameter, drill } => {
                if drill >= diameter {
                    return Err("plated via has no annulus".into());
                }
                micron(*drill)?;
                micron(*diameter)?;
                holes.entry(*drill).or_default().insert(c.at);
                for layer in span.0..=span.1.min(bottom) {
                    let a = &mut cu[layer];
                    a.select(&format!("C,{}", mm(*diameter)));
                    writeln!(a.body, "%TO.N,{net}*%").unwrap();
                    a.point(c.at, "03");
                    a.body.push_str("%TD*%\n");
                }
            }
            Shape::Region { outline, side } => {
                // A filled region is a Gerber region: G36, its closed contour, G37. No
                // aperture is involved, so none is defined for it.
                let contour: Vec<Point> = outline
                    .iter()
                    .map(|v| [c.at[0] + v[0], c.at[1] + v[1]])
                    .collect();
                for v in &contour {
                    for coordinate in *v {
                        micron(coordinate)?;
                    }
                }
                let index = match side {
                    Side::Top => span.0,
                    _ => span.1.min(bottom),
                };
                let a = &mut cu[index];
                writeln!(a.body, "%TO.N,{net}*%").unwrap();
                a.region(&contour);
                a.body.push_str("%TD*%\n");
            }
        }
    }
    let mut outline = Artwork::new("Profile,NP");
    outline.select(&format!("C,{}", mm(100_000)));
    let [x, y] = d.board.min;
    let [u, v] = d.board.max;
    outline.point([x, y], "02");
    for p in [[u, y], [u, v], [x, v], [x, y]] {
        outline.point(p, "01");
    }
    let mut drill = "M48\n; #@! TF.FileFunction,Plated,1,2,PTH\nMETRIC\n".to_owned();
    // One tool per finished diameter, whether it drills holes, routes slots or both. A board
    // without a slot keeps its tool table exactly.
    let tools: BTreeMap<i64, usize> = holes
        .keys()
        .chain(slots.keys())
        .copied()
        .collect::<BTreeSet<i64>>()
        .into_iter()
        .zip(1..)
        .collect();
    for (diam, tool) in &tools {
        writeln!(drill, "T{tool}C{}", mm(*diam)).unwrap();
    }
    drill.push_str("%\nG90\n");
    for (diam, pts) in &holes {
        writeln!(drill, "T{}", tools[diam]).unwrap();
        for p in pts {
            let [x, y] = up(*p);
            writeln!(drill, "X{}Y{}", mm(x), mm(y)).unwrap();
        }
    }
    // The slots come last: `G00` puts the file in rout mode until a `G05`, and no drill hit
    // follows them. Each is one stroke of the slot's width from one end to the other.
    for (width, paths) in &slots {
        writeln!(drill, "T{}", tools[width]).unwrap();
        for [a, b] in paths {
            let ([ax, ay], [bx, by]) = (up(*a), up(*b));
            writeln!(
                drill,
                "G00X{}Y{}\nM15\nG01X{}Y{}\nM16",
                mm(ax),
                mm(ay),
                mm(bx),
                mm(by)
            )
            .unwrap();
        }
    }
    drill.push_str("M30\n");
    ipc.push_str("999\n");
    let mut files = Files::new();
    for (index, artwork) in cu.into_iter().enumerate() {
        files.insert(
            copper_name(index, count, &layers.names[index]),
            artwork.finish(),
        );
    }
    let [tm, bm] = mask;
    let mut job = format!(
        "{{\n  \"GeneralSpecs\": {{ \"ProjectId\": {{ \"Name\": \"board-{}\" }}, \"Size\": {{ \"X\": {}, \"Y\": {} }}, \"LayerNumber\": {count} }},\n  \"FilesAttributes\": [\n",
        doc.id(),
        mm(u - x),
        mm(v - y)
    );
    for (index, layer) in layers.names.iter().enumerate() {
        writeln!(
            job,
            "    {{ \"Path\": \"{}\", \"FileFunction\": \"{}\" }}{}",
            copper_name(index, count, layer),
            copper_function(index, count),
            if index + 1 == count { "" } else { "," }
        )
        .unwrap();
    }
    job.push_str("  ],\n  \"Dialect\": \"Gerber X2, metric XNC drills, IPC-D-356A test data, CSV lists\",\n  \"Coordinates\": \"Board top view, millimetres, y up (the board's y reversed), counter-clockwise rotation, origin at the source origin\"\n}\n");
    for (name, text) in [
        ("mask-top.gbr", tm.finish()),
        ("mask-bottom.gbr", bm.finish()),
        ("profile.gbr", outline.finish()),
        ("plated.xnc", drill),
        ("netlist.d356", ipc),
        ("placement.csv", placements),
        ("bom.csv", bom),
        ("job.gbrjob", job),
        (
            "revision.txt",
            format!(
                "Board revision {revision}\nTop view, mm, y up (the board's y reversed), CCW rotation. Mask openings match lands. Vias tented. No paste, notes or silkscreen in this profile.\nStack: {}\n",
                layers.names.join(" ")
            ),
        ),
    ] {
        files.insert(name.into(), text);
    }
    Ok(files)
}

/// A placement's `rotation` as the IPC-2581 document states it, beside its `mirror`.
///
/// IPC-2581C section 3.3 (draft of June 2020) turns a placed shape counter-clockwise as seen
/// from the top and then mirrors it by setting x to −x: "1) modify the origin; 2) apply rotation;
/// 3) mirror image; and 4) scale" (sections 3.3.2 and 3.3.3, and Figure 3). The crate places a
/// mirrored package the other way round: it reflects y, then turns by θ. In this document, whose
/// positions and package frames are all y-reversed, an unmirrored part is a turn of −θ, and a
/// mirrored one is a turn of θ + 180° followed by the x mirror, because Mx·R(θ + 180°) =
/// R(−θ)·My. So a mirrored part at 30 degrees states 210, neither 30 nor −30.
///
/// KiCad 10.0.3 does not follow that rule for a back part: it writes the angle it stores with
/// `mirror="true"` (a back footprint stored at 30° is `rotation="30.0" mirror="true"`), which
/// reproduces its own package pins only if the mirror reflects y **before** the turn. Its pads,
/// holes and component locations agree with this document's; only the mirrored component's
/// stated angle differs, by that convention.
fn ipc2581_placement_turn(i: &Instance) -> i32 {
    if i.mirrored {
        (i.rotation_mdeg + 180_000).rem_euclid(360_000)
    } else {
        export_turn(i.rotation_mdeg)
    }
}

/// The schema-valid name of the drill layer that spans copper layers `from` to `to`, counted
/// from one.
fn drill_layer(from: usize, to: usize) -> String {
    format!("DRILL_{from}_{to}")
}

/// A land's shape as an IPC-2581 standard primitive, sized in its own frame: the pad's `Xform`
/// turns it. An outlined land is a `Contour` of its board polygon about the pad's location,
/// already turned, so it states no rotation of its own.
fn ipc2581_feature(land: &Land, local: &[Point]) -> String {
    match land {
        Land::Circle { diameter } => format!("<Circle diameter=\"{}\"/>", mm_trim(*diameter)),
        Land::Rect { size } => format!(
            "<RectCenter width=\"{}\" height=\"{}\"/>",
            mm_trim(size[0]),
            mm_trim(size[1])
        ),
        Land::Oval { size } => format!(
            "<Oval width=\"{}\" height=\"{}\"/>",
            mm_trim(size[0]),
            mm_trim(size[1])
        ),
        Land::RoundRect { size, radius } => format!(
            "<RectRound width=\"{}\" height=\"{}\" radius=\"{}\" upperRight=\"true\" upperLeft=\"true\" lowerLeft=\"true\" lowerRight=\"true\"/>",
            mm_trim(size[0]),
            mm_trim(size[1]),
            mm_trim(*radius)
        ),
        Land::Polygon { .. } => format!("<Contour>{}</Contour>", ipc2581_polygon(local)),
    }
}

/// A closed polygon: `PolyBegin` at the first vertex, a `PolyStepSegment` to each of the others
/// and one back to the first.
fn ipc2581_polygon(points: &[Point]) -> String {
    let mut text = String::from("<Polygon>");
    for (k, p) in points.iter().chain(points.first()).enumerate() {
        let tag = if k == 0 {
            "PolyBegin"
        } else {
            "PolyStepSegment"
        };
        write!(
            text,
            "<{tag} x=\"{}\" y=\"{}\"/>",
            mm_trim(p[0]),
            mm_trim(p[1])
        )
        .unwrap();
    }
    text.push_str("</Polygon>");
    text
}

/// The `Xform` a turned primitive takes, or nothing at all for an unturned one.
fn ipc2581_xform(mdeg: i32) -> String {
    if mdeg.rem_euclid(360_000) == 0 {
        String::new()
    } else {
        format!(
            "<Xform rotation=\"{}\"/>",
            deg_trim(mdeg.rem_euclid(360_000))
        )
    }
}

/// The same parts, holes and stack as one IPC-2581 revision C document that validates against
/// the published schema (`IPC-2581C.xsd`). The document states the board with y up: a board
/// point at (x, y) mm is written at (x, −y) mm and every angle is reversed with it
/// ([`export_turn`], `ipc2581_placement_turn`), so it is one frame throughout and a reader
/// rebuilds the board from it alone.
///
/// Each copper layer is a `CONDUCTOR` layer whose order the `Stackup` states by `sequence`, and
/// each distinct hole span is a `DRILL` layer whose `Span` names the copper it joins. A layer's
/// copper is a `LayerFeature` of one `Set` per net: a pad is its location, the land's own
/// primitive turned by an `Xform` and a `PinRef`; a track is a `Line` with its `LineDesc`; a
/// filled region is a `Contour`. A hole is a `Hole` named `<reference>.<pin>`, and a slot the
/// schema's `SlotCavity` of an `Oval`, turned with its part; vias are named `VIA<n>`. The
/// history's dates are the epoch: the document is a pure function of the revision it names.
pub fn export_ipc2581(doc: &Document, revision: u64, layers: &Layers) -> Result<String> {
    let stack = crate::rules::stack::Stack::standard(&layers.names)?;
    export_ipc2581_stack(doc, revision, layers, stack.plies())
}

/// IPC-2581C from the same construction used by the physical board. Layer
/// references distinguish individual dielectric sublayers in production order.
pub fn export_ipc2581_stack(
    doc: &Document,
    revision: u64,
    layers: &Layers,
    plies: &[crate::rules::stack::Ply],
) -> Result<String> {
    ipc_stack(doc, revision, layers, plies, None)
}

fn ipc_stack(
    doc: &Document,
    revision: u64,
    layers: &Layers,
    plies: &[crate::rules::stack::Ply],
    art: Option<&shop::Artwork>,
) -> Result<String> {
    use crate::rules::stack::Ply;
    let mut construction = Vec::new();
    let mut copper = Vec::new();
    let mut stack_nm = 0_i64;
    for (index, ply) in plies.iter().enumerate() {
        let (name, thickness, dielectric) = match ply {
            Ply::Copper { name, thickness } => {
                copper.push(name.clone());
                (name.clone(), *thickness, false)
            }
            Ply::Dielectric { kind, material, thickness, permittivity } => {
                if !permittivity.is_finite() || *permittivity < 1.0 {
                    return Err("Invalid dielectric permittivity".into());
                }
                (format!("Insulator{}-{}-{}-Er{}", index + 1, kind, material, permittivity), *thickness, true)
            }
        };
        if thickness <= 0 || name.chars().any(char::is_control) {
            return Err(format!("Invalid physical layer {name}"));
        }
        stack_nm = stack_nm.checked_add(thickness).ok_or("Stack thickness overflow")?;
        construction.push((name, thickness, dielectric));
    }
    if copper != layers.names || !matches!(plies.first(), Some(Ply::Copper {..}))
        || !matches!(plies.last(), Some(Ply::Copper {..}))
        || plies.windows(2).any(|w| matches!(w, [Ply::Copper{..}, Ply::Copper{..}])) {
        return Err("The physical stack must insulate the board's copper layers in order".into());
    }
    if revision != doc.revision() {
        return Err("stale fabrication revision".into());
    }
    if !(2..=64).contains(&layers.names.len()) {
        return Err("a fabrication stack is 2 to 64 copper layers".into());
    }
    let d = doc.design();
    d.validate()?;
    let frame = AssemblyFrame {
        stack_nm,
        origin_nm: [0, 0],
    };
    let at = |p: Point| {
        let [x, y] = up(p);
        format!("x=\"{}\" y=\"{}\"", mm_trim(x), mm_trim(y))
    };
    let count = layers.names.len();
    let step = format!("board-{}", doc.id());
    // Every hole and slot, by the copper span it joins, as the drill layer that states it.
    struct Drilled {
        net: String,
        text: String,
    }
    let mut drilled: BTreeMap<(usize, usize), Vec<Drilled>> = BTreeMap::new();
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
            // Every contact of the terminal with a hole through the board is drilled, a repeated
            // ground's hole as much as the first, each named by its own contact.
            let contacts = t.resolved_contacts();
            if !contacts.iter().any(|c| c.hole.through()) {
                continue;
            }
            let pin = Pin { instance, terminal };
            let net = d
                .select(pin)
                .and_then(|s| s.net)
                .map(|n| d.nets[&n].name.clone())
                .unwrap_or_default();
            for (k, c) in contacts.iter().enumerate() {
                if !c.hole.through() {
                    continue;
                }
                let span = pad_span(layers, i, c);
                let name = xml(&format!("{}.{}", i.label, contact_name(t, k, c)));
                let text = if c.hole.routed() {
                    let slot = crate::contact_slot(i, c).ok_or_else(|| {
                        format!("pad {} has a slot outside the board frame", c.pad)
                    })?;
                    // The schema's SlotCavityType: a Location, an Xform and one feature. The Oval
                    // is as wide as the slot is long, so its long axis is the slot's, at the
                    // slot's board angle reversed with the document's y.
                    format!(
                        "<SlotCavity name=\"{name}\" platingStatus=\"PLATED\" plusTol=\"0\" minusTol=\"0\"><Location {}/><Xform rotation=\"{}\"/><Oval width=\"{}\" height=\"{}\"/></SlotCavity>",
                        at(slot.centre),
                        deg_trim(export_turn(slot.axis_mdeg)),
                        mm_trim(slot.length),
                        mm_trim(slot.width)
                    )
                } else {
                    let centre = crate::contact_hole_at(i, c).ok_or_else(|| {
                        format!("pad {} has a hole outside the board frame", c.pad)
                    })?;
                    format!(
                        "<Hole name=\"{name}\" diameter=\"{}\" platingStatus=\"PLATED\" plusTol=\"0\" minusTol=\"0\" {}/>",
                        mm_trim(c.hole.drill()),
                        at(centre)
                    )
                };
                drilled.entry(span).or_default().push(Drilled {
                    net: net.clone(),
                    text,
                });
            }
        }
    }
    for (index, (&id, c)) in d.board.copper.iter().enumerate() {
        if let Shape::Via { drill, .. } = &c.shape {
            drilled
                .entry(layers.span_of(id, &c.shape))
                .or_default()
                .push(Drilled {
                    net: d.nets[&c.net].name.clone(),
                    text: format!(
                        "<Hole name=\"VIA{}\" diameter=\"{}\" platingStatus=\"VIA\" plusTol=\"0\" minusTol=\"0\" {}/>",
                        index + 1,
                        mm_trim(*drill),
                        at(c.at)
                    ),
                });
        }
    }

    if let Some(art) = art {
        for h in &art.unplated {
            drilled.entry((0, count - 1)).or_default().push(Drilled {
                net: String::new(), text: h.xml(),
            });
        }
    }
    let mut text = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    text.push_str("<IPC-2581 revision=\"C\" xmlns=\"http://webstds.ipc.org/2581\">\n");
    writeln!(
        text,
        "  <Content roleRef=\"Owner\"><FunctionMode mode=\"FABRICATION\"/><StepRef name=\"{step}\"/>"
    )
    .unwrap();
    for (layer, _, _) in &construction {
        writeln!(text, "    <LayerRef name=\"{}\"/>", xml(layer)).unwrap();
    }
    if let Some(art) = art {
        art.references(&mut text);
    }
    for &(from, to) in drilled.keys() {
        writeln!(
            text,
            "    <LayerRef name=\"{}\"/>",
            drill_layer(from + 1, to + 1)
        )
        .unwrap();
    }
    text.push_str("    <BomRef name=\"assembly\"/>\n  </Content>\n");
    text.push_str("  <LogisticHeader><Role id=\"Owner\" roleFunction=\"SENDER\"/><Enterprise id=\"Lince\" code=\"NONE\"/><Person name=\"Lince\" enterpriseRef=\"Lince\" roleRef=\"Owner\"/></LogisticHeader>\n");
    writeln!(
        text,
        "  <HistoryRecord number=\"{revision}\" origination=\"1970-01-01T00:00:00Z\" software=\"Lince\" lastChange=\"1970-01-01T00:00:00Z\"><FileRevision fileRevisionId=\"{revision}\" comment=\"board revision {revision}\"><SoftwarePackage name=\"lince-ecad\" vendor=\"Lince\" revision=\"{}\"><Certification certificationStatus=\"SELFTEST\"/></SoftwarePackage></FileRevision></HistoryRecord>",
        env!("CARGO_PKG_VERSION")
    )
    .unwrap();
    // The parts list, by part revision, with every reference it populates.
    writeln!(
        text,
        "  <Bom name=\"assembly\"><BomHeader assembly=\"{step}\" revision=\"{revision}\"><StepRef name=\"{step}\"/></BomHeader>"
    )
    .unwrap();
    let fitted = |i: &Instance| art.is_none_or(|a| !a.omitted.contains(&i.label));
    let part_name = |i: &Instance| {
        let p = &d.parts[&i.part];
        art.and_then(|a| a.parts.get(&i.label)).cloned()
            .unwrap_or_else(|| format!("{} {} {}", p.library, p.symbol, p.version))
    };
    let mut groups: BTreeMap<(Id, String), Vec<&Instance>> = BTreeMap::new();
    for i in d.instances.values() {
        groups.entry((i.part,part_name(i))).or_default().push(i);
    }
    let face_name = |i: &Instance| &layers.names[if i.mirrored { layers.bottom() } else { 0 }];
    for ((part, name), members) in &groups {
        let p = &d.parts[part];
        writeln!(
            text,
            "    <BomItem OEMDesignNumberRef=\"{}\" quantity=\"{}\" pinCount=\"{}\" category=\"ELECTRICAL\" description=\"{}\">",
            xml(name),
            members.iter().filter(|i| fitted(i)).count(),
            p.terminals.len(),
            xml(&p.footprint)
        )
        .unwrap();
        for i in members {
            writeln!(
                text,
                "      <RefDes name=\"{}\" populate=\"{}\" layerRef=\"{}\"/>",
                xml(&i.label),
                fitted(i),
                xml(face_name(i))
            )
            .unwrap();
        }
        writeln!(
            text,
            "      <Characteristics category=\"ELECTRICAL\"><Textual definitionSource=\"Lince\" textualCharacteristicName=\"Footprint\" textualCharacteristicValue=\"{}\"/></Characteristics>\n    </BomItem>",
            xml(&p.footprint)
        )
        .unwrap();
    }
    text.push_str("  </Bom>\n");
    writeln!(text, "  <Ecad name=\"{step}\">").unwrap();
    text.push_str("    <CadHeader units=\"MILLIMETER\"/>\n    <CadData>\n");
    for (index, layer) in layers.names.iter().enumerate() {
        let side = if index == 0 {
            "TOP"
        } else if index + 1 == count {
            "BOTTOM"
        } else {
            "INTERNAL"
        };
        writeln!(
            text,
            "      <Layer name=\"{}\" layerFunction=\"CONDUCTOR\" side=\"{side}\" polarity=\"POSITIVE\"/>",
            xml(layer)
        )
        .unwrap();
    }
    if let Some(art) = art {
        art.layers(&mut text);
    }
    for (layer, _, _) in construction.iter().filter(|p| p.2) {
        writeln!(text, "      <Layer name=\"{}\" layerFunction=\"DIELBASE\" side=\"INTERNAL\" polarity=\"POSITIVE\"/>", xml(layer)).unwrap();
    }
    for &(from, to) in drilled.keys() {
        writeln!(
            text,
            "      <Layer name=\"{}\" layerFunction=\"DRILL\" side=\"ALL\" polarity=\"POSITIVE\"><Span fromLayer=\"{}\" toLayer=\"{}\"/></Layer>",
            drill_layer(from + 1, to + 1),
            xml(&layers.names[from]),
            xml(&layers.names[to])
        )
        .unwrap();
    }
    writeln!(
        text,
        "      <Stackup name=\"stack\" overallThickness=\"{0}\" tolPlus=\"0\" tolMinus=\"0\" whereMeasured=\"METAL\" stackupStatus=\"PROPOSED\"><StackupGroup name=\"laminate\" thickness=\"{0}\" tolPlus=\"0\" tolMinus=\"0\">",
        mm_trim(frame.stack_nm)
    )
    .unwrap();
    for (index, (layer, thickness, _)) in construction.iter().enumerate() {
        writeln!(
            text,
            "        <StackupLayer layerOrGroupRef=\"{}\" thickness=\"{}\" tolPlus=\"0\" tolMinus=\"0\" sequence=\"{}\"/>",
            xml(layer), mm_trim(*thickness), index + 1
        ).unwrap();
    }
    text.push_str("      </StackupGroup></Stackup>\n");
    writeln!(text, "      <Step name=\"{step}\" type=\"BOARD\">").unwrap();
    text.push_str("        <Datum x=\"0\" y=\"0\"/>\n");
    let [x0, y0] = d.board.min;
    let [x1, y1] = d.board.max;
    writeln!(
        text,
        "        <Profile>{}</Profile>",
        art.map(shop::Artwork::profile).unwrap_or_else(||
            ipc2581_polygon(&[up([x0, y0]), up([x1, y0]), up([x1, y1]), up([x0, y1])]))
    )
    .unwrap();
    // Placements. The side is the layer the body sits on; a mirrored package sits on the back.
    for i in d.instances.values() {
        let part = &d.parts[&i.part];
        let mount = if part
            .terminals
            .values()
            .any(|t| t.resolved_contacts().iter().any(|c| c.hole.through()))
        {
            "THMT"
        } else {
            "SMT"
        };
        let turn = ipc2581_placement_turn(i);
        let xform = if i.mirrored {
            format!("<Xform rotation=\"{}\" mirror=\"true\"/>", deg_trim(turn))
        } else {
            ipc2581_xform(turn)
        };
        writeln!(
            text,
            "        <Component refDes=\"{}\" part=\"{}\" layerRef=\"{}\" mountType=\"{mount}\">{xform}<Location {}/></Component>",
            xml(&i.label),
            xml(&part_name(i)),
            xml(face_name(i)),
            at(i.board_at)
        )
        .unwrap();
    }
    if let Some(art) = art {
        art.features(&mut text);
    }
    // Layer features: the real copper, per layer, grouped by the net each piece declares.
    for (index, layer) in layers.names.iter().enumerate() {
        let mut sets: BTreeMap<&str, String> = BTreeMap::new();
        for (&instance, i) in &d.instances {
            for (&terminal, t) in &d.parts[&i.part].terminals {
                // Every contact of the terminal is a pad of its own on the terminal's net, named
                // by its own contact: an exposed pad stands beside the pin it shares a function
                // with rather than vanishing into it.
                let pin = Pin { instance, terminal };
                let contacts = t.resolved_contacts();
                for (k, c) in contacts.iter().enumerate() {
                    let span = pad_span(layers, i, c);
                    if index < span.0 || index > span.1 {
                        continue;
                    }
                    let s = d.select(pin).ok_or("invalid terminal")?;
                    let net = s.net.map(|n| d.nets[&n].name.as_str()).unwrap_or("N/C");
                    let centre = crate::contact_at(i, c.offset)
                        .ok_or_else(|| format!("pad {} lies outside the board frame", c.pad))?;
                    let land = &c.land;
                    // The primitive is the land's own axis-aligned shape and the `Xform` turns
                    // it, so the angle stated here is the land's orientation on the board — the
                    // placement's turn with the land's own, the land's own reversed where the
                    // package is mirrored — reversed with the document's y as the pad's position
                    // is. The land's shape is symmetric about its own axes, so no mirror is
                    // stated for it. An outlined land is written as its board polygon instead,
                    // already turned.
                    let (feature, turn) = match land {
                        Land::Polygon { .. } => {
                            let local: Vec<Point> = crate::contact_land_outline(i, c)
                                .iter()
                                .map(|v| up([v[0] - centre[0], v[1] - centre[1]]))
                                .collect();
                            (ipc2581_feature(land, &local), 0)
                        }
                        _ => (
                            ipc2581_feature(land, &[]),
                            export_turn(land_rotation(i, c.rotation_mdeg)),
                        ),
                    };
                    writeln!(
                        sets.entry(net).or_default(),
                        "            <Pad>{}<Location {}/>{feature}<PinRef componentRef=\"{}\" pin=\"{}\"/></Pad>",
                        ipc2581_xform(turn),
                        at(centre),
                        xml(&i.label),
                        xml(contact_name(t, k, c))
                    )
                    .unwrap();
                }
            }
        }
        for (&id, c) in &d.board.copper {
            let span = layers.span_of(id, &c.shape);
            if index < span.0 || index > span.1 {
                continue;
            }
            let body = sets.entry(d.nets[&c.net].name.as_str()).or_default();
            match &c.shape {
                Shape::Track { end, width, .. } => {
                    let [sx, sy] = up(c.at);
                    let [ex, ey] = up(*end);
                    writeln!(
                        body,
                        "            <Features><Line startX=\"{}\" startY=\"{}\" endX=\"{}\" endY=\"{}\"><LineDesc lineEnd=\"ROUND\" lineWidth=\"{}\"/></Line></Features>",
                        mm_trim(sx),
                        mm_trim(sy),
                        mm_trim(ex),
                        mm_trim(ey),
                        mm_trim(*width)
                    )
                    .unwrap();
                }
                Shape::Via { diameter, .. } => writeln!(
                    body,
                    "            <Pad><Location {}/><Circle diameter=\"{}\"/></Pad>",
                    at(c.at),
                    mm_trim(*diameter)
                )
                .unwrap(),
                Shape::Region { outline, .. } => {
                    let points: Vec<Point> = outline
                        .iter()
                        .map(|p| up([c.at[0] + p[0], c.at[1] + p[1]]))
                        .collect();
                    writeln!(
                        body,
                        "            <Features><Contour>{}</Contour></Features>",
                        ipc2581_polygon(&points)
                    )
                    .unwrap();
                }
            }
        }
        if sets.is_empty() {
            continue;
        }
        writeln!(text, "        <LayerFeature layerRef=\"{}\">", xml(layer)).unwrap();
        for (net, body) in sets {
            writeln!(text, "          <Set net=\"{}\">", xml(net)).unwrap();
            text.push_str(&body);
            text.push_str("          </Set>\n");
        }
        text.push_str("        </LayerFeature>\n");
    }
    // Holes, by the drill layer of the span each one joins, grouped by net.
    for (&(from, to), holes) in &drilled {
        writeln!(
            text,
            "        <LayerFeature layerRef=\"{}\">",
            drill_layer(from + 1, to + 1)
        )
        .unwrap();
        let mut sets: BTreeMap<&str, String> = BTreeMap::new();
        for h in holes {
            writeln!(
                sets.entry(h.net.as_str()).or_default(),
                "            {}",
                h.text
            )
            .unwrap();
        }
        for (net, body) in sets {
            if net.is_empty() {
                text.push_str("          <Set>\n");
            } else {
                writeln!(text, "          <Set net=\"{}\">", xml(net)).unwrap();
            }
            text.push_str(&body);
            text.push_str("          </Set>\n");
        }
        text.push_str("        </LayerFeature>\n");
    }
    text.push_str("      </Step>\n    </CadData>\n  </Ecad>\n</IPC-2581>\n");
    if text.len() > 16 * 1024 * 1024 {
        return Err("IPC-2581 delivery exceeds the publication budget".into());
    }
    Ok(text)
}

/// Read the IPC electrical test records alone without access to a design or its exporter.
pub fn read_netlist(text: &str) -> Result<BTreeMap<(String, String), String>> {
    if text.len() > 16 * 1024 * 1024
        || !text.starts_with("P  CODE 00\nP  UNITS CUST 1\n")
        || !text.ends_with("999\n")
    {
        return Err("unsupported IPC-D-356 header or footer".into());
    }
    let mut pins = BTreeMap::new();
    for l in text.lines().skip(2).take_while(|l| *l != "999") {
        if !l.is_ascii()
            || l.len() < 54
            || !(l.starts_with("317") || l.starts_with("327"))
            || &l[26..27] != "-"
        {
            return Err("invalid test record".into());
        }
        let key = (
            l[20..26].trim_end().to_string(),
            l[27..31].trim_end().to_string(),
        );
        let net = l[3..17].trim_end();
        if pins.insert(key, net.into()).is_some() {
            return Err("duplicate test point".into());
        }
    }
    Ok(pins)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A surface terminal on `side`, with the layer set that side implies.
    fn surface(side: Side) -> Terminal {
        Terminal {
            pad: "1".into(),
            pin: "1".into(),
            land: Land::Rect {
                size: [1_200_000, 1_200_000],
            },
            side: side.clone(),
            layers: LayerSet::for_side(&side),
            ..Terminal::default()
        }
    }
    /// The same terminal with a hole through the board.
    fn through() -> Terminal {
        let mut t = surface(Side::Both);
        t.hole = Hole::Round {
            diameter: 1_000_000,
        };
        t.drill = 1_000_000;
        t
    }
    /// A terminal's own contact, resolved, as every writer here reads it.
    fn first(t: Terminal) -> Contact {
        t.resolved_contacts().remove(0)
    }
    fn occurrence(mirrored: bool) -> Instance {
        let mut i = Instance::placed(1, 1, "R1".into(), [0, 0], [0, 0]);
        i.mirrored = mirrored;
        i
    }

    /// The one rule this writer reads for every face it states: a mirrored placement puts a
    /// surface land's copper, mask and paste on the back, an unmirrored one leaves them on the
    /// front, and a land that passes through the board is the same land from either face.
    #[test]
    fn a_mirrored_surface_land_takes_the_facing_copper_mask_and_paste() {
        let front = placed_layers(&occurrence(false), &first(surface(Side::Top)));
        assert_eq!(front.copper, ["F.Cu"]);
        assert_eq!(front.mask, ["F.Mask"]);
        assert_eq!(front.paste, ["F.Paste"]);

        let back = placed_layers(&occurrence(true), &first(surface(Side::Top)));
        assert_eq!(back.copper, ["B.Cu"], "the copper is on the back");
        assert_eq!(back.mask, ["B.Mask"], "and so is the mask opening");
        assert_eq!(back.paste, ["B.Paste"], "and so is the paste");
        assert_eq!(back.side(), Side::Bottom);

        let hole = placed_layers(&occurrence(true), &first(through()));
        assert_eq!(
            hole.copper,
            ["*.Cu"],
            "a hole through the board is both faces"
        );
        assert_eq!(hole.mask, ["*.Mask"]);

        // And the span those sets give on the two-layer stack: index 0 is the front artwork,
        // index 1 the back, and a through hole spans both.
        let layers = Layers::two_sided();
        assert_eq!(
            pad_span(&layers, &occurrence(false), &first(surface(Side::Top))),
            (0, 0)
        );
        assert_eq!(
            pad_span(&layers, &occurrence(true), &first(surface(Side::Top))),
            (1, 1)
        );
        assert_eq!(pad_span(&layers, &occurrence(true), &first(through())), (0, 1));
    }
}
