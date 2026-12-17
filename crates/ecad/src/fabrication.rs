//! Bounded fabrication export. The common frame is the board's unmirrored top view.
//! All artworks and plated drills share the source origin. Refuse unsupported IPC field sizes.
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
//! Every angle this profile states about a land is the angle that land has **on the board**, not
//! the one it has inside its own footprint: the placement's turn with the land's own, the land's
//! own reversed where the package is mirrored. That rule is `land_rotation`, written once and
//! read by every artwork, by the IPC-D-356 `R` field and by the IPC-2581 pad primitive's
//! `rotation`. A land's `sizeX`/`sizeY` and its `X`/`Y` extent fields stay the land's own
//! axis-aligned size, because the stated rotation is what turns them. The Gerber artworks, the
//! drill file, `placement.csv` and IPC-D-356 all state positions and angles in the one board
//! frame. The IPC-2581 document alone reverses y for its positions, so it reverses every angle
//! with them (`ipc2581_turn`), and a mirrored part takes that standard's own mirror rule
//! (`ipc2581_placement_turn`).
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
use crate::routing::{AssemblyFrame, Layers, to_assembly};
use std::fmt::Write;
pub type Files = BTreeMap<String, String>;
fn mm(n: i64) -> String {
    format!("{:.6}", n as f64 / 1e6)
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
    fn point(&mut self, p: Point, op: &str) {
        writeln!(self.body, "X{}Y{}D{op}*", p[0], p[1]).unwrap();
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

/// The layer set a terminal's land occupies on the board: the set its package states, on the
/// facing side where the placement is mirrored. A surface land of a mirrored package is copper,
/// mask and paste on the back, never on the front.
fn placed_layers(i: &Instance, t: &Terminal) -> LayerSet {
    let set = t.layers();
    if i.mirrored { set.flipped() } else { set }
}

/// The copper span that land occupies on `layers`. A hole through the board reaches every copper
/// layer from either face, so a mirror leaves a through-hole land where it was.
fn pad_span(layers: &Layers, i: &Instance, t: &Terminal) -> (usize, usize) {
    layers.span_of_set(&placed_layers(i, t), t.hole().through())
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
/// revision note, from one checked revision on the stack `layers`.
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
        let degrees = if i.rotation_mdeg % 1000 == 0 {
            format!("{}", i.rotation_mdeg / 1000)
        } else {
            format!("{:.3}", f64::from(i.rotation_mdeg) / 1000.)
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
            mm(i.board_at[1]),
            degrees,
            if i.mirrored { "Bottom" } else { "Top" }
        )
        .unwrap();
        quantity.entry(i.part).or_default().push(name.into());
        for (&term, t) in &part.terminals {
            let pin = field(&t.pin, 4)?;
            let s = d
                .select(Pin {
                    instance: id,
                    terminal: term,
                })
                .ok_or("invalid terminal")?;
            let net = s.net.map(|n| d.nets[&n].name.as_str()).unwrap_or("N/C");
            let p = s.board_at;
            let land = t.land();
            let [xd, yd] = land.extent();
            let diam = micron(land.min_extent())?;
            let drill = micron(t.drill())?;
            if !(1..=9999).contains(&diam) || !(0..diam).contains(&drill) {
                return Err("unsupported IPC pad dimensions".into());
            }
            // A slot is routed along its own centre line, wherever its offset puts it; a round
            // hole is drilled at the land.
            if let Hole::Slot { .. } = t.hole() {
                let slot = crate::placed_slot(i, t)
                    .ok_or_else(|| format!("pad {} has a slot outside the board frame", t.pad))?;
                slots.entry(slot.width).or_default().insert(slot.ends);
            } else if drill > 0 {
                holes.entry(t.drill()).or_default().insert(p);
            }
            // An outlined land is written from its real board polygon about the flash point,
            // so the aperture carries the placement transform the pad actually has.
            let local: Vec<Point> = match land {
                Land::Polygon { .. } => d
                    .pad_outline(Pin {
                        instance: id,
                        terminal: term,
                    })
                    .ok_or("invalid pad outline")?
                    .into_iter()
                    .map(|v| [v[0] - p[0], v[1] - p[1]])
                    .collect(),
                _ => Vec::new(),
            };
            let definition = aperture(&land, &local, land_rotation(i, t.rotation_mdeg), &t.pad)?;
            let span = pad_span(layers, i, t);
            for layer in span.0..=span.1.min(bottom) {
                let a = &mut cu[layer];
                a.apply(&definition);
                writeln!(a.body, "%TO.N,{net}*%\n%TO.P,{name},{pin}*%").unwrap();
                a.point(p, "03");
                a.body.push_str("%TD*%\n");
            }
            // The mask opens on the faces the land's own copper reaches, so the flip the span
            // already carries puts a mirrored land's opening on the back artwork with its copper.
            for (index, face) in [(0usize, 0usize), (bottom, 1)] {
                if span.0 <= index && index <= span.1 {
                    let m = &mut mask[face];
                    m.apply(&definition);
                    m.point(p, "03");
                }
            }
            // Test access names the face the probe reaches, which is the land's own face after
            // the mirror: `pad_side` is `placed_layers(i, t).side()` under another name.
            let access = if t.hole().through() {
                0
            } else {
                match crate::pad_side(i, t) {
                    Side::Top => 1,
                    Side::Bottom => 2,
                    Side::Both => 0,
                }
            };
            // IPC-D-356A has one hole field: a diameter, at the land's own point. It has none for
            // a slot's length, direction or offset, so a slot keeps its narrow width here and the
            // release review refuses the board by pad rather than ship it as a round hole.
            let hole = if drill > 0 {
                format!("D{drill:04}P")
            } else {
                "      ".into()
            };
            let op = if drill > 0 { "317" } else { "327" };
            // `X` and `Y` are the land's own extent and `R` turns it, so `R` is the land's
            // board orientation, by the one rule `land_rotation` states: the same quantity the
            // aperture macros and the IPC-2581 pad primitive carry.
            let rotation = (land_rotation(i, t.rotation_mdeg) / 1000) as u32;
            let (xdim, ydim) = if matches!(land, Land::Circle { .. }) {
                (diam, 0)
            } else {
                (micron(xd)?, micron(yd)?)
            };
            writeln!(ipc,"{op}{net:<14}   {name:<6}-{pin:<4} {hole}A{access:02}X{:+07}Y{:+07}X{xdim:04}Y{ydim:04}R{rotation:03} S0",micron(p[0])?,micron(p[1])?).unwrap();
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
            writeln!(drill, "X{}Y{}", mm(p[0]), mm(p[1])).unwrap();
        }
    }
    // The slots come last: `G00` puts the file in rout mode until a `G05`, and no drill hit
    // follows them. Each is one stroke of the slot's width from one end to the other.
    for (width, paths) in &slots {
        writeln!(drill, "T{}", tools[width]).unwrap();
        for [a, b] in paths {
            writeln!(
                drill,
                "G00X{}Y{}\nM15\nG01X{}Y{}\nM16",
                mm(a[0]),
                mm(a[1]),
                mm(b[0]),
                mm(b[1])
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
    job.push_str("  ],\n  \"Dialect\": \"Gerber X2, metric XNC drills, IPC-D-356A test data, CSV lists\",\n  \"Coordinates\": \"Board top view, millimetres, counter-clockwise rotation, origin at the source origin\"\n}\n");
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
                "Board revision {revision}\nTop view, mm, CCW rotation. Mask openings match lands. Vias tented. No paste, notes or silkscreen in this profile.\nStack: {}\n",
                layers.names.join(" ")
            ),
        ),
    ] {
        files.insert(name.into(), text);
    }
    Ok(files)
}

/// A board angle as the IPC-2581 document states it. That document reverses y, and reversing an
/// axis reverses every turn, so an angle is written negated: a land at 90 degrees on the board is
/// a land at 270 degrees in the document, as its position at (x, −y) requires.
fn ipc2581_turn(board_mdeg: i32) -> i32 {
    board_mdeg.checked_neg().unwrap_or(0).rem_euclid(360_000)
}

/// A placement's `rotation` as the IPC-2581 document states it, beside its `mirror`.
///
/// IPC-2581C section 3.3 (draft of June 2020) turns a placed shape counter-clockwise as seen
/// from the top and then mirrors it by setting x to −x: "1) modify the origin; 2) apply rotation;
/// 3) mirror image; and 4) scale" (sections 3.3.2 and 3.3.3, and Figure 3). The crate places a
/// mirrored package the other way round: it reflects y, then turns by θ. In this document, whose
/// positions and package frames are all y-reversed, an unmirrored part is a turn of −θ, and a
/// mirrored one is a turn of θ + 180° followed by the x mirror, because Mx·R(θ + 180°) =
/// R(−θ)·My. So a mirrored part at 30 degrees states 210, neither 30 nor −30. KiCad's IPC-2581
/// writer states the same rule for a flipped footprint, −θ − 180° in its own y-down frame.
fn ipc2581_placement_turn(i: &Instance) -> i32 {
    if i.mirrored {
        (i.rotation_mdeg + 180_000).rem_euclid(360_000)
    } else {
        ipc2581_turn(i.rotation_mdeg)
    }
}

/// The same parts, holes and stack as one IPC-2581 revision C document. The export reverses y
/// relative to the board frame: a top view at (x, y) mm is written at (x, −y) mm, and every angle
/// is reversed with it (`ipc2581_turn`, `ipc2581_placement_turn`), so the document is one frame
/// throughout and a reader rebuilds the board from it alone.
pub fn export_ipc2581(doc: &Document, revision: u64, layers: &Layers) -> Result<String> {
    if revision != doc.revision() {
        return Err("stale fabrication revision".into());
    }
    if !(2..=64).contains(&layers.names.len()) {
        return Err("a fabrication stack is 2 to 64 copper layers".into());
    }
    let d = doc.design();
    d.validate()?;
    let frame = AssemblyFrame {
        stack_nm: 1_600_000,
        origin_nm: [0, 0],
    };
    let at = |p: Point, side: Side| {
        let [x, y, _] = to_assembly(&frame, p, side);
        format!("x=\"{}\" y=\"{}\"", mm_trim(x), mm_trim(y))
    };
    let mut text = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    writeln!(
        text,
        "<IPC-2581 xmlns=\"http://webstds.ipc.org/2581\" revision=\"C\">"
    )
    .unwrap();
    writeln!(
        text,
        "  <Content><FunctionMode mode=\"FABRICATION\"/><StepRef name=\"board-{}\"/></Content>",
        doc.id()
    )
    .unwrap();
    writeln!(text, "  <Ecad name=\"board-{}\">", doc.id()).unwrap();
    text.push_str("    <CadData>\n");
    for (index, layer) in layers.names.iter().enumerate() {
        let side = if index == 0 {
            "TOP"
        } else if index + 1 == layers.names.len() {
            "BOTTOM"
        } else {
            "INTERNAL"
        };
        writeln!(
            text,
            "      <Layer name=\"{}\" layerFunction=\"CONDUCTOR\" side=\"{side}\" sequence=\"{}\"/>",
            xml(layer),
            index + 1
        )
        .unwrap();
    }
    writeln!(
        text,
        "      <Stackup overallThickness=\"{}\" whereMeasured=\"METAL\"/>",
        mm_trim(frame.stack_nm)
    )
    .unwrap();
    writeln!(text, "      <Step name=\"board-{}\">", doc.id()).unwrap();
    // Placements. The side is the layer the body sits on; a mirrored package sits on the back.
    for i in d.instances.values() {
        let face = if i.mirrored { layers.bottom() } else { 0 };
        writeln!(
            text,
            "        <Component refDes=\"{}\" layerRef=\"{}\" packageRef=\"{}\" mirror=\"{}\" rotation=\"{}\"><Location {}/></Component>",
            xml(&i.label),
            xml(&layers.names[face]),
            xml(&d.parts[&i.part].footprint),
            i.mirrored,
            deg_trim(ipc2581_placement_turn(i)),
            at(i.board_at, if i.mirrored { Side::Bottom } else { Side::Top })
        )
        .unwrap();
    }
    // Holes: plated component holes first, then vias, each with its span.
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
            if !t.hole().through() {
                continue;
            }
            let p = d
                .select(Pin { instance, terminal })
                .ok_or("invalid terminal")?
                .board_at;
            let span = pad_span(layers, i, t);
            if let Hole::Slot { .. } = t.hole() {
                let slot = crate::placed_slot(i, t)
                    .ok_or_else(|| format!("pad {} has a slot outside the board frame", t.pad))?;
                // The schema's SlotCavityType: a Location, an Xform and one feature. The Oval is
                // as wide as the slot is long, so its long axis is the slot's, at the slot's
                // board angle reversed with the document's y.
                writeln!(
                    text,
                    "        <SlotCavity name=\"{}.{}\" platingStatus=\"PLATED\" plusTol=\"0\" minusTol=\"0\" refDes=\"{}\" pin=\"{}\" spanFrom=\"{}\" spanTo=\"{}\"><Location {}/><Xform rotation=\"{}\"/><Oval width=\"{}\" height=\"{}\"/></SlotCavity>",
                    xml(&i.label),
                    xml(&t.pin),
                    xml(&i.label),
                    xml(&t.pin),
                    span.0 + 1,
                    span.1 + 1,
                    at(slot.centre, Side::Both),
                    deg_trim(ipc2581_turn(slot.axis_mdeg)),
                    mm_trim(slot.length),
                    mm_trim(slot.width)
                )
                .unwrap();
                continue;
            }
            writeln!(
                text,
                "        <Hole platingStatus=\"PLATED\" diameter=\"{}\" refDes=\"{}\" pin=\"{}\" spanFrom=\"{}\" spanTo=\"{}\" {}/>",
                mm_trim(t.drill()),
                xml(&i.label),
                xml(&t.pin),
                span.0 + 1,
                span.1 + 1,
                at(p, Side::Both)
            )
            .unwrap();
        }
    }
    for (&id, c) in &d.board.copper {
        if let Shape::Via { drill, .. } = &c.shape {
            let span = layers.span_of(id, &c.shape);
            writeln!(
                text,
                "        <Hole platingStatus=\"VIA\" diameter=\"{}\" spanFrom=\"{}\" spanTo=\"{}\" {}/>",
                mm_trim(*drill),
                span.0 + 1,
                span.1 + 1,
                at(c.at, Side::Both)
            )
            .unwrap();
        }
    }
    // Layer features: the real copper, per layer, grouped by the net each piece declares.
    for (index, layer) in layers.names.iter().enumerate() {
        writeln!(text, "        <LayerFeature layerRef=\"{}\">", xml(layer)).unwrap();
        let mut sets: BTreeMap<&str, String> = BTreeMap::new();
        for (&instance, i) in &d.instances {
            for (&terminal, t) in &d.parts[&i.part].terminals {
                let span = pad_span(layers, i, t);
                if index < span.0 || index > span.1 {
                    continue;
                }
                let s = d
                    .select(Pin { instance, terminal })
                    .ok_or("invalid terminal")?;
                let net = s.net.map(|n| d.nets[&n].name.as_str()).unwrap_or("N/C");
                let land = t.land();
                // `sizeX` and `sizeY` are the primitive's own axis-aligned extent and
                // `rotation` turns it, so the angle stated here is the land's orientation on
                // the board — the placement's turn with the land's own, the land's own
                // reversed where the package is mirrored — and never the land's angle inside
                // its footprint, which says nothing about where the copper actually points.
                // It is reversed with the document's y, as the pad's position is. The land's
                // shape is symmetric about its own axes, so no mirror is stated for it.
                let [w, h] = land.extent();
                let body = sets.entry(net).or_default();
                writeln!(
                    body,
                    "            <Pad><Location {}/><StandardPrimitive sizeX=\"{}\" sizeY=\"{}\" rotation=\"{}\"/><PinRef componentRef=\"{}\" pin=\"{}\"/></Pad>",
                    at(s.board_at, Side::Both),
                    mm_trim(w),
                    mm_trim(h),
                    deg_trim(ipc2581_turn(land_rotation(i, t.rotation_mdeg))),
                    xml(&i.label),
                    xml(&t.pin)
                )
                .unwrap();
            }
        }
        for (&id, c) in &d.board.copper {
            let span = layers.span_of(id, &c.shape);
            if index < span.0 || index > span.1 {
                continue;
            }
            let net = d.nets[&c.net].name.as_str();
            let body = sets.entry(net).or_default();
            match &c.shape {
                Shape::Track { end, width, .. } => {
                    let [sx, sy, _] = to_assembly(&frame, c.at, Side::Both);
                    let [ex, ey, _] = to_assembly(&frame, *end, Side::Both);
                    writeln!(
                        body,
                        "            <Features><Line startX=\"{}\" startY=\"{}\" endX=\"{}\" endY=\"{}\" width=\"{}\"/></Features>",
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
                    "            <Pad><Location {}/><StandardPrimitive sizeX=\"{}\" sizeY=\"{}\" rotation=\"0\"/></Pad>",
                    at(c.at, Side::Both),
                    mm_trim(*diameter),
                    mm_trim(*diameter)
                )
                .unwrap(),
                Shape::Region { outline, .. } => {
                    let mut points = String::new();
                    for p in outline {
                        let [px, py, _] =
                            to_assembly(&frame, [c.at[0] + p[0], c.at[1] + p[1]], Side::Both);
                        write!(
                            points,
                            "<PolyStepSegment x=\"{}\" y=\"{}\"/>",
                            mm_trim(px),
                            mm_trim(py)
                        )
                        .unwrap();
                    }
                    writeln!(
                        body,
                        "            <Features><Polygon>{points}</Polygon></Features>"
                    )
                    .unwrap();
                }
            }
        }
        for (net, body) in sets {
            writeln!(text, "          <Set net=\"{}\">", xml(net)).unwrap();
            text.push_str(&body);
            text.push_str("          </Set>\n");
        }
        text.push_str("        </LayerFeature>\n");
    }
    text.push_str("      </Step>\n    </CadData>\n  </Ecad>\n");
    // The parts list, by part revision, with every reference it populates.
    text.push_str("  <Bom name=\"assembly\">\n");
    let mut groups: BTreeMap<Id, Vec<&str>> = BTreeMap::new();
    for i in d.instances.values() {
        groups.entry(i.part).or_default().push(i.label.as_str());
    }
    for (part, labels) in groups {
        let p = &d.parts[&part];
        writeln!(
            text,
            "    <BomItem OEMDesignNumberRef=\"{}\" quantity=\"{}\" category=\"ELECTRICAL\">",
            xml(&format!("{} {} {}", p.library, p.symbol, p.version)),
            labels.len()
        )
        .unwrap();
        for label in labels {
            writeln!(
                text,
                "      <RefDes name=\"{}\" packageRef=\"{}\" populate=\"true\"/>",
                xml(label),
                xml(&p.footprint)
            )
            .unwrap();
        }
        text.push_str("    </BomItem>\n");
    }
    text.push_str("  </Bom>\n</IPC-2581>\n");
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
        let front = placed_layers(&occurrence(false), &surface(Side::Top));
        assert_eq!(front.copper, ["F.Cu"]);
        assert_eq!(front.mask, ["F.Mask"]);
        assert_eq!(front.paste, ["F.Paste"]);

        let back = placed_layers(&occurrence(true), &surface(Side::Top));
        assert_eq!(back.copper, ["B.Cu"], "the copper is on the back");
        assert_eq!(back.mask, ["B.Mask"], "and so is the mask opening");
        assert_eq!(back.paste, ["B.Paste"], "and so is the paste");
        assert_eq!(back.side(), Side::Bottom);

        let hole = placed_layers(&occurrence(true), &through());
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
            pad_span(&layers, &occurrence(false), &surface(Side::Top)),
            (0, 0)
        );
        assert_eq!(
            pad_span(&layers, &occurrence(true), &surface(Side::Top)),
            (1, 1)
        );
        assert_eq!(pad_span(&layers, &occurrence(true), &through()), (0, 1));
    }
}
