//! Independent reader for the two-layer, circular-land export profile.
//! All geometric operations below use integer micrometres. Net attributes never join copper.
use crate::{
    Design, Document, Pin, Point, Result, Shape, Side,
    geometry::{Land, Sets},
    rules::Object,
};
use std::collections::{BTreeMap, BTreeSet};

type Terminal = (String, String);
type Holes = BTreeMap<Point, i64>;

pub struct Review {
    pub packages: usize,
    pub holes: usize,
    pub terminals: usize,
    pub nets: usize,
}

fn um(nm: i64) -> Result<i64> {
    if nm % 1000 != 0 || nm.unsigned_abs() > 999_999_000 {
        return Err(format!("unrepresentable coordinate {nm} nm"));
    }
    Ok(nm / 1000)
}
fn point([x, y]: Point) -> Result<Point> {
    Ok([um(x)?, um(y)?])
}
fn integer(s: &str) -> Result<i64> {
    s.parse().map_err(|_| format!("invalid integer {s:?}"))
}
fn mm(s: &str) -> Result<i64> {
    let (a, b) = s.split_once('.').ok_or("expected decimal mm")?;
    if b.len() != 6 || !b.bytes().all(|c| c.is_ascii_digit()) {
        return Err(format!("invalid mm value {s:?}"));
    }
    um(integer(&format!("{a}{b}"))?)
}

fn body<'a>(s: &'a str, start: &str, end: &str) -> Result<&'a str> {
    s.strip_prefix(start)
        .and_then(|s| s.strip_suffix(end))
        .ok_or_else(|| format!("unsupported record, expected {start:?} … {end:?}"))
}

fn plated(s: &str) -> Result<Holes> {
    let data = body(
        s,
        "M48\n; #@! TF.FileFunction,Plated,1,2,PTH\nMETRIC\n",
        "M30\n",
    )?;
    let (tools, records) = data
        .split_once("%\nG90\n")
        .ok_or("missing absolute drill mode")?;
    let mut sizes = BTreeMap::new();
    for line in tools.lines() {
        let (t, size) = line.split_once('C').ok_or("missing drill diameter")?;
        let diameter = mm(size)?;
        if !t.starts_with('T') || diameter <= 0 || sizes.insert(t, diameter).is_some() {
            return Err(format!("invalid drill tool {line}"));
        }
    }
    let mut holes = Holes::new();
    let mut selected = None;
    for line in records.lines() {
        if line.starts_with('T') {
            selected = Some(*sizes.get(line).ok_or("unknown drill tool")?);
        } else {
            let (x, y) = line
                .strip_prefix('X')
                .and_then(|s| s.split_once('Y'))
                .ok_or("invalid plated hole")?;
            let at = [mm(x)?, mm(y)?];
            if holes
                .insert(at, selected.ok_or("missing drill selection")?)
                .is_some()
            {
                return Err(format!("duplicate drill at {at:?} µm"));
            }
        }
    }
    Ok(holes)
}

struct Stroke {
    land: Land,
    label: String,
    pin: Option<Terminal>,
}

fn copper(s: &str, top: bool, strokes: &mut Vec<Stroke>) -> Result<()> {
    let layer = if top { "L1,Top" } else { "L2,Bot" };
    let header = format!("%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,Copper,{layer}*%\n%LPD*%\n");
    let (tools, records) = body(s, &header, "M02*\n")?
        .split_once("G01*\n")
        .ok_or("expected linear artwork")?;
    let mut apertures = BTreeMap::new();
    for line in tools.lines() {
        let (id, size) = body(line, "%ADD", "*%")?
            .split_once("C,")
            .ok_or("expected circular aperture")?;
        let size = mm(size)?;
        if size <= 0 || apertures.insert(id, size).is_some() {
            return Err("invalid aperture".into());
        }
    }
    let mut lines = records.lines().peekable();
    while let Some(select) = lines.next() {
        let diameter = *apertures
            .get(body(select, "D", "*")?)
            .ok_or("unknown aperture")?;
        let label = body(lines.next().ok_or("missing net")?, "%TO.N,", "*%")?.to_owned();
        let pin = if let Some(p) = lines.next_if(|s| s.starts_with("%TO.P,")) {
            let (reference, number) = body(p, "%TO.P,", "*%")?
                .split_once(',')
                .ok_or("invalid TO.P")?;
            Some((reference.to_owned(), number.to_owned()))
        } else {
            None
        };
        let coordinate = |l: &str, suffix: &str| -> Result<Point> {
            let (x, y) = body(l, "X", suffix)?
                .split_once('Y')
                .ok_or("invalid artwork position")?;
            point([integer(x)?, integer(y)?])
        };
        let first = lines.next().ok_or("missing artwork position")?;
        let (start, end) = if first.ends_with("D03*") {
            let at = coordinate(first, "D03*")?;
            (at, at)
        } else {
            if pin.is_some() {
                return Err("terminal attached to track".into());
            }
            (
                coordinate(first, "D02*")?,
                coordinate(lines.next().ok_or("missing track end")?, "D01*")?,
            )
        };
        if lines.next() != Some("%TD*%") || strokes.len() >= 4096 {
            return Err("invalid or oversized artwork for connectivity review".into());
        }
        let land = Land {
            id: Object::Copper(strokes.len() as u64),
            side: if top { Side::Top } else { Side::Bottom },
            start,
            end,
            diameter,
            drill: 0,
            net: None,
        };
        strokes.push(Stroke { land, label, pin });
    }
    Ok(())
}

// CSV subset of the board profile. Quoted cells can contain commas and escaped quotes.
fn csv(text: &str, header: &str) -> Result<Vec<[String; 6]>> {
    let mut lines = text.lines();
    if lines.next() != Some(header) {
        return Err("incorrect CSV columns".into());
    }
    lines
        .map(|line| {
            let mut cells = Vec::new();
            let mut chars = line.chars().peekable();
            loop {
                let mut cell = String::new();
                if chars.next_if_eq(&'"').is_some() {
                    loop {
                        let c = chars.next().ok_or("incomplete quoted CSV field")?;
                        if c == '"' && chars.next_if_eq(&'"').is_none() {
                            break;
                        }
                        cell.push(c);
                    }
                } else {
                    while let Some(c) = chars.next_if(|c| *c != ',') {
                        cell.push(c);
                    }
                }
                cells.push(cell);
                match chars.next() {
                    None => break,
                    Some(',') if cells.len() < 6 => (),
                    _ => return Err("invalid CSV separator".into()),
                }
            }
            cells
                .try_into()
                .map_err(|_| "invalid CSV field count".into())
        })
        .collect()
}

fn assembly(design: &Design, bom: &str, placements: &str) -> Result<()> {
    let mut expected = BTreeMap::new();
    let mut groups: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for i in design.instances.values() {
        expected.insert(i.label.as_str(), i);
        groups.entry(i.part).or_default().insert(i.label.as_str());
    }
    for [library, version, symbol, footprint, quantity, refs] in
        csv(bom, "library,version,symbol,footprint,quantity,references")?
    {
        let labels = refs.split_whitespace().collect::<BTreeSet<_>>();
        let i = labels
            .first()
            .and_then(|l| expected.get(l))
            .ok_or("unknown BOM reference")?;
        let part = &design.parts[&i.part];
        if groups.remove(&i.part).as_ref() != Some(&labels)
            || integer(&quantity)? != labels.len() as i64
            || refs.split_whitespace().count() != labels.len()
            || library != part.library
            || version != part.version
            || symbol != part.symbol
            || footprint != part.footprint
        {
            return Err(format!("BOM group differs for {refs}"));
        }
    }
    if !groups.is_empty() {
        return Err("missing BOM group".into());
    }
    for [reference, footprint, x, y, angle, side] in csv(
        placements,
        "reference,footprint,x_mm,y_mm,rotation_deg,side",
    )? {
        let i = expected
            .remove(reference.as_str())
            .ok_or("unknown or duplicate placement")?;
        if footprint != design.parts[&i.part].footprint
            || [mm(&x)?, mm(&y)?] != point(i.board_at)?
            || integer(&angle)? != i64::from(i.quarter_turns) * 90
            || side != "Top"
        {
            return Err(format!("placement differs for {reference}"));
        }
    }
    if !expected.is_empty() {
        return Err("missing placement".into());
    }
    Ok(())
}

/// Reconstruct terminal partitions from the delivered files. Require a plated annulus
/// on both sides at each drill. A single-sided flash cannot conduct through the board.
pub fn compare(doc: &Document, files: &BTreeMap<String, String>) -> Result<Review> {
    let get = |name: &str| {
        files
            .get(name)
            .filter(|f| f.len() <= 4 * 1024 * 1024)
            .map(String::as_str)
            .ok_or_else(|| format!("missing or oversized {name}"))
    };
    let d = doc.design();
    assembly(d, get("bom.csv")?, get("placement.csv")?)?;
    let holes = plated(get("plated.xnc")?)?;
    let mut strokes = vec![];
    copper(get("top.gbr")?, true, &mut strokes)?;
    copper(get("bottom.gbr")?, false, &mut strokes)?;
    let mut expected = Holes::new();
    let mut pads = BTreeMap::new();
    let mut terminals = BTreeMap::new();
    for (&instance, i) in &d.instances {
        for (&terminal, t) in &d.parts[&i.part].terminals {
            let pin = (i.label.clone(), t.pin.clone());
            let selection = d
                .select(Pin { instance, terminal })
                .ok_or("missing terminal")?;
            let at = point(selection.board_at)?;
            if t.drill > 0 {
                expected.insert(at, um(t.drill)?);
            }
            for top in [true, false] {
                if t.side == Side::Both || (t.side == Side::Top) == top {
                    pads.insert((pin.clone(), top), (at, um(t.diameter)?));
                }
            }
            terminals.insert(pin, selection.net);
        }
    }
    for c in d.board.copper.values() {
        if let Shape::Via { drill, .. } = &c.shape {
            expected.insert(point(c.at)?, um(*drill)?);
        }
    }
    if holes != expected {
        let at = holes
            .keys()
            .chain(expected.keys())
            .find(|p| holes.get(*p) != expected.get(*p));
        return Err(format!("plated hole or diameter mismatch at {at:?} µm"));
    }
    let mut sets = Sets::new(strokes.len());
    let mut annuli = BTreeMap::new();
    for (idx, s) in strokes.iter().enumerate() {
        let a = &s.land;
        let top = a.side == Side::Top;
        if let Some(pin) = &s.pin {
            if pads.remove(&(pin.clone(), top)) != Some((a.start, a.diameter)) {
                return Err(format!("incorrect TO.P or land for {pin:?}"));
            }
        }
        if a.start == a.end && holes.get(&a.start).is_some_and(|drill| *drill < a.diameter) {
            annuli.insert((a.start, top), idx);
        }
        for (j, other) in strokes[..idx].iter().enumerate() {
            if a.side == other.land.side && a.spacing(&other.land).0 <= 0.0 {
                sets.join(idx, j);
            }
        }
    }
    if !pads.is_empty() {
        return Err("missing terminal flash".into());
    }
    for &at in holes.keys() {
        let layer = |top| {
            annuli
                .get(&(at, top))
                .copied()
                .ok_or_else(|| format!("missing annulus at {at:?} µm"))
        };
        sets.join(layer(true)?, layer(false)?);
    }
    let mut groups = BTreeMap::new();
    let mut connected = BTreeMap::new();
    for (idx, s) in strokes.iter().enumerate() {
        let Some(pin) = &s.pin else { continue };
        let net = terminals[pin];
        let root = sets.root(idx);
        if let Some((old, other)) = groups.insert(root, (net, pin)) {
            if old != net || (net.is_none() && other != pin) {
                return Err(format!("short between {pin:?} and {other:?}"));
            }
        }
        if let Some(id) = net
            && connected.insert(id, root).is_some_and(|old| old != root)
        {
            return Err(format!("open copper on {} at {pin:?}", d.nets[&id].name));
        }
    }
    for (idx, s) in strokes.iter().enumerate() {
        let &(net, pin) = groups
            .get(&sets.root(idx))
            .ok_or("isolated copper without terminal")?;
        let name = net.map_or("N/C", |id| d.nets[&id].name.as_str());
        if name != s.label {
            return Err(format!("TO.N differs from copper at {pin:?}"));
        }
    }
    Ok(Review {
        packages: d.instances.len(),
        holes: holes.len(),
        terminals: terminals.len(),
        nets: connected.len(),
    })
}
