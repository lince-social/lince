use super::*;
use crate::routing::{AssemblyFrame, Layers};
use std::fmt::Write;
pub mod shop;
pub type Files = BTreeMap<String, String>;
fn mm(n: i64) -> String {
    format!("{:.6}", n as f64 / 1e6)
}
fn up(p: Point) -> Point {
    [p[0], p[1].saturating_neg()]
}
fn export_turn(board_mdeg: i32) -> i32 {
    board_mdeg.checked_neg().unwrap_or(0).rem_euclid(360_000)
}
fn deg_trim(mdeg: i32) -> String {
    let text = format!("{:.3}", f64::from(mdeg) / 1000.);
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".into()
    } else {
        trimmed.into()
    }
}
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
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
const ROUND_RECT_MACRO: &str = "LINCERNDRECT";
const ROUND_RECT_BODY: &str = concat!(
    "21,1,$1-2x$3,$2,0,0,$4*\n",
    "21,1,$1,$2-2x$3,0,0,$4*\n",
    "1,1,2x$3,$1/2-$3,$2/2-$3,$4*\n",
    "1,1,2x$3,0-$1/2+$3,$2/2-$3,$4*\n",
    "1,1,2x$3,0-$1/2+$3,0-$2/2+$3,$4*\n",
    "1,1,2x$3,$1/2-$3,0-$2/2+$3,$4*\n"
);

const RECT_MACRO: &str = "LINCERECT";
const RECT_BODY: &str = "21,1,$1,$2,0,0,$3*\n";
const OVAL_MACRO: &str = "LINCEOVAL";
const OVAL_BODY: &str = concat!(
    "21,1,$1-$2,$2,0,0,$3*\n",
    "1,1,$2,$1/2-$2/2,0,$3*\n",
    "1,1,$2,0-$1/2+$2/2,0,$3*\n"
);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Aperture {
    definition: String,
    macro_def: Option<(String, String)>,
}
impl Aperture {
    fn standard(definition: String) -> Self {
        Self {
            definition,
            macro_def: None,
        }
    }
}

fn macro_name(prefix: &str, body: &str) -> String {
    let digest = <[u8; 32]>::from(<sha2::Sha256 as sha2::Digest>::digest(body.as_bytes()));
    let hex: String = digest[..8].iter().map(|b| format!("{b:02X}")).collect();
    format!("{prefix}{hex}")
}

fn outline_macro(vertices: &[Point]) -> String {
    let mut body = format!("4,1,{}", vertices.len());
    for p in vertices.iter().chain(vertices.first()) {
        write!(body, ",{},{}", mm(p[0]), mm(p[1])).unwrap();
    }
    body.push_str(",0*\n");
    body
}

fn quarter(rotation_mdeg: i32) -> Option<bool> {
    if rotation_mdeg.rem_euclid(90_000) != 0 {
        return None;
    }
    Some(rotation_mdeg.rem_euclid(180_000) != 0)
}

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
    fn apply(&mut self, aperture: &Aperture) {
        if let Some((name, body)) = &aperture.macro_def {
            self.macros.insert(name.clone(), body.clone());
        }
        self.select(&aperture.definition);
    }
    fn point(&mut self, p: Point, op: &str) {
        let [x, y] = up(p);
        writeln!(self.body, "X{x}Y{y}D{op}*").unwrap();
    }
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
fn land_rotation(i: &Instance, land_mdeg: i32) -> i32 {
    let total = if i.mirrored {
        i.rotation_mdeg - land_mdeg
    } else {
        i.rotation_mdeg + land_mdeg
    };
    total.rem_euclid(360_000)
}

fn placed_layers(i: &Instance, c: &Contact) -> LayerSet {
    let set = c.layers.clone();
    if i.mirrored { set.flipped() } else { set }
}

fn pad_span(layers: &Layers, i: &Instance, c: &Contact) -> (usize, usize) {
    layers.span_of_set(&placed_layers(i, c), c.hole.through())
}

pub(crate) fn contact_name<'a>(t: &'a Terminal, k: usize, c: &'a Contact) -> &'a str {
    if k == 0 && !t.pin.is_empty() { &t.pin } else { &c.pad }
}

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

pub fn export(doc: &Document, revision: u64) -> Result<Files> {
    let mut files = export_stack(doc, revision, &Layers::two_sided())?;
    files.remove("job.gbrjob");
    Ok(files)
}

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
    let mut slots: BTreeMap<i64, BTreeSet<[Point; 2]>> = BTreeMap::new();
    let mut ipc = "P  CODE 00\nP  UNITS CUST 1\n".to_owned();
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
        let turn = export_turn(i.rotation_mdeg);
        let degrees = if turn % 1000 == 0 {
            format!("{}", turn / 1000)
        } else {
            format!("{:.3}", f64::from(turn) / 1000.)
        };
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
        let mut stated_names: BTreeSet<String> = BTreeSet::new();
        for (&term, t) in &part.terminals {
            let s = d
                .select(Pin {
                    instance: id,
                    terminal: term,
                })
                .ok_or("invalid terminal")?;
            let net = s.net.map(|n| d.nets[&n].name.as_str()).unwrap_or("N/C");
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
                for (index, face) in [(0usize, 0usize), (bottom, 1)] {
                    if span.0 <= index && index <= span.1 {
                        let m = &mut mask[face];
                        m.apply(&definition);
                        m.point(p, "03");
                    }
                }
                let access = if c.hole.through() {
                    0
                } else {
                    match crate::contact_side(i, c) {
                        Side::Top => 1,
                        Side::Bottom => 2,
                        Side::Both => 0,
                    }
                };
                let hole = if drill > 0 {
                    format!("D{drill:04}P")
                } else {
                    "      ".into()
                };
                let op = if drill > 0 { "317" } else { "327" };
                let rotation = (land_rotation(i, c.rotation_mdeg) / 1000) as u32;
                let exact = if c.hole.routed() {
                    p
                } else {
                    hole_at.unwrap_or(p)
                };
                let probe = up(exact);
                let stated = [micron_rounded(probe[0])?, micron_rounded(probe[1])?];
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

fn ipc2581_placement_turn(i: &Instance) -> i32 {
    if i.mirrored {
        (i.rotation_mdeg + 180_000).rem_euclid(360_000)
    } else {
        export_turn(i.rotation_mdeg)
    }
}

fn drill_layer(from: usize, to: usize) -> String {
    format!("DRILL_{from}_{to}")
}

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

pub fn export_ipc2581(doc: &Document, revision: u64, layers: &Layers) -> Result<String> {
    let stack = crate::rules::stack::Stack::standard(&layers.names)?;
    export_ipc2581_stack(doc, revision, layers, stack.plies())
}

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
    struct Drilled {
        net: String,
        text: String,
    }
    let mut drilled: BTreeMap<(usize, usize), Vec<Drilled>> = BTreeMap::new();
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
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
    for (index, layer) in layers.names.iter().enumerate() {
        let mut sets: BTreeMap<&str, String> = BTreeMap::new();
        for (&instance, i) in &d.instances {
            for (&terminal, t) in &d.parts[&i.part].terminals {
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
    fn through() -> Terminal {
        let mut t = surface(Side::Both);
        t.hole = Hole::Round {
            diameter: 1_000_000,
        };
        t.drill = 1_000_000;
        t
    }
    fn first(t: Terminal) -> Contact {
        t.resolved_contacts().remove(0)
    }
    fn occurrence(mirrored: bool) -> Instance {
        let mut i = Instance::placed(1, 1, "R1".into(), [0, 0], [0, 0]);
        i.mirrored = mirrored;
        i
    }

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
