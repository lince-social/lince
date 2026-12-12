//! Bounded two-layer fabrication export. The common frame is the board's unmirrored top view.
//! All artworks and plated drills share the source origin. Refuse unsupported IPC field sizes.
use super::*;
use std::fmt::Write;
pub type Files = BTreeMap<String, String>;
fn mm(n: i64) -> String {
    format!("{:.6}", n as f64 / 1e6)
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
struct Artwork {
    body: String,
    tools: BTreeMap<i64, usize>,
    function: &'static str,
}
impl Artwork {
    fn new(function: &'static str) -> Self {
        Self {
            body: String::new(),
            tools: BTreeMap::new(),
            function,
        }
    }
    fn select(&mut self, d: i64) {
        let next = self.tools.len() + 10;
        let t = self.tools.entry(d).or_insert(next);
        writeln!(self.body, "D{t}*").unwrap();
    }
    fn point(&mut self, p: Point, op: &str) {
        writeln!(self.body, "X{}Y{}D{op}*", p[0], p[1]).unwrap();
    }
    fn finish(self) -> String {
        let mut text = format!(
            "%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,{}*%\n%LPD*%\n",
            self.function
        );
        for (d, t) in self.tools {
            writeln!(text, "%ADD{t}C,{}*%", mm(d)).unwrap();
        }
        format!("{text}G01*\n{}M02*\n", self.body)
    }
}
/// All files are returned together after revision and format admission. Callers can publish atomically.
pub fn export(doc: &Document, revision: u64) -> Result<Files> {
    if revision != doc.revision() {
        return Err("stale fabrication revision".into());
    }
    let d = doc.design();
    d.validate()?;
    for coordinate in d.board.min.into_iter().chain(d.board.max) {
        micron(coordinate)?;
    }
    let mut cu = [Artwork::new("Copper,L1,Top"), Artwork::new("Copper,L2,Bot")];
    let mut mask = [
        Artwork::new("Soldermask,Top"),
        Artwork::new("Soldermask,Bot"),
    ];
    let mut holes: BTreeMap<i64, BTreeSet<Point>> = BTreeMap::new();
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
        writeln!(
            placements,
            "{},{},{},{},{},Top",
            csv(name),
            csv(&part.footprint),
            mm(i.board_at[0]),
            mm(i.board_at[1]),
            i.quarter_turns as u16 * 90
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
            let diam = micron(t.diameter)?;
            let drill = micron(t.drill)?;
            if !(1..=9999).contains(&diam) || !(0..diam).contains(&drill) {
                return Err("unsupported IPC pad dimensions".into());
            }
            if drill > 0 {
                holes.entry(t.drill).or_default().insert(p);
            }
            for j in sides(&t.side) {
                let a = &mut cu[*j];
                a.select(t.diameter);
                writeln!(a.body, "%TO.N,{net}*%\n%TO.P,{name},{pin}*%").unwrap();
                a.point(p, "03");
                a.body.push_str("%TD*%\n");
                let m = &mut mask[*j];
                m.select(t.diameter);
                m.point(p, "03");
            }
            let access = match t.side {
                Side::Both => 0,
                Side::Top => 1,
                Side::Bottom => 2,
            };
            let hole = if drill > 0 {
                format!("D{drill:04}P")
            } else {
                "      ".into()
            };
            let op = if drill > 0 { "317" } else { "327" };
            writeln!(ipc,"{op}{net:<14}   {name:<6}-{pin:<4} {hole}A{access:02}X{:+07}Y{:+07}X{diam:04}Y0000R000 S0",micron(p[0])?,micron(p[1])?).unwrap();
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
    for c in d.board.copper.values() {
        for coordinate in c.at {
            micron(coordinate)?;
        }
        let net = &d.nets[&c.net].name;
        match &c.shape {
            Shape::Track { width, end, side } => {
                micron(*width)?;
                for &coordinate in end {
                    micron(coordinate)?;
                }
                for j in sides(side) {
                    let a = &mut cu[*j];
                    a.select(*width);
                    writeln!(a.body, "%TO.N,{net}*%").unwrap();
                    a.point(c.at, "02");
                    a.point(*end, "01");
                    a.body.push_str("%TD*%\n");
                }
            }
            Shape::Via { diameter, drill } => {
                if drill >= diameter {
                    return Err("plated via has no annulus".into());
                }
                micron(*drill)?;
                micron(*diameter)?;
                holes.entry(*drill).or_default().insert(c.at);
                for a in &mut cu {
                    a.select(*diameter);
                    writeln!(a.body, "%TO.N,{net}*%").unwrap();
                    a.point(c.at, "03");
                    a.body.push_str("%TD*%\n");
                }
            }
        }
    }
    let mut outline = Artwork::new("Profile,NP");
    outline.select(100_000);
    let [x, y] = d.board.min;
    let [u, v] = d.board.max;
    outline.point([x, y], "02");
    for p in [[u, y], [u, v], [x, v], [x, y]] {
        outline.point(p, "01");
    }
    let mut drill = "M48\n; #@! TF.FileFunction,Plated,1,2,PTH\nMETRIC\n".to_owned();
    for (i, (diam, _)) in holes.iter().enumerate() {
        writeln!(drill, "T{}C{}", i + 1, mm(*diam)).unwrap();
    }
    drill.push_str("%\nG90\n");
    for (i, (_, pts)) in holes.iter().enumerate() {
        writeln!(drill, "T{}", i + 1).unwrap();
        for p in pts {
            writeln!(drill, "X{}Y{}", mm(p[0]), mm(p[1])).unwrap();
        }
    }
    drill.push_str("M30\n");
    ipc.push_str("999\n");
    let [top, bot] = cu;
    let [tm, bm] = mask;
    Ok([("top.gbr",top.finish()),("bottom.gbr",bot.finish()),("mask-top.gbr",tm.finish()),("mask-bottom.gbr",bm.finish()),("profile.gbr",outline.finish()),("plated.xnc",drill),("netlist.d356",ipc),("placement.csv",placements),("bom.csv",bom),("revision.txt",format!("Board revision {revision}\nTop view, mm, CCW rotation. Mask openings match lands. Vias tented. No paste, notes or silkscreen in this profile.\n"))].into_iter().map(|(n,v)|(n.into(),v)).collect())
}
fn sides(side: &Side) -> &'static [usize] {
    match side {
        Side::Both => &[0, 1],
        Side::Top => &[0],
        Side::Bottom => &[1],
    }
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
