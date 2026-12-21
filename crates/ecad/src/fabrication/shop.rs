//! IPC manufacturing from a single native board, including the geometry that
//! cannot be represented by the rectangular electrical design on its own.
use super::*;
use crate::kicad::{
    self,
    board::{self, Shape as Area},
    finished::{self, Finished},
    footprint::{DrillHole, Pad, PadShape},
    frame::BoardHole,
    sexpr::Node,
};
use crate::rules::{
    pairs::Constraints,
    process::{self, Process},
};
use std::collections::{BTreeMap, BTreeSet};

mod markings;

pub struct Job {
    pub xml: String,
    /// Readable in the recipient preview. Any entry prevents release.
    pub blocks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Opening {
    pub at: Point,
    pub turn: i32,
    pub land: Land,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stroke {
    pub from: Point,
    pub to: Point,
    pub width: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub text: Option<String>,
    pub lines: Vec<Stroke>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bore {
    pub name: String,
    pub at: Point,
    pub shape: DrillHole,
    pub turn: i32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Probe {
    pub layer: String,
    pub at: Point,
    pub via: bool,
}
#[derive(Default)]
pub(crate) struct Artwork {
    pub rings: Vec<Vec<Point>>,
    pub openings: BTreeMap<String, Vec<Opening>>,
    pub marks: BTreeMap<String, Vec<Mark>>,
    pub probes: BTreeMap<String, Vec<Probe>>,
    pub parts: BTreeMap<String, String>,
    pub omitted: BTreeSet<String>,
    pub unplated: Vec<Bore>,
}
/// All artwork coordinates here are in the delivery frame.
fn xy([x, y]: Point) -> String {
    format!("x=\"{}\" y=\"{}\"", mm_trim(x), mm_trim(y))
}
impl Bore {
    pub(super) fn xml(&self) -> String {
        let name = xml(&self.name);
        let loc = xy(self.at);
        match self.shape {
            DrillHole::Circle(d) => format!(
                "<Hole name=\"{name}\" diameter=\"{}\" platingStatus=\"NONPLATED\" plusTol=\"0\" minusTol=\"0\" {loc}/>",
                mm_trim(d)
            ),
            DrillHole::Oval([w, h]) => format!(
                "<SlotCavity name=\"{name}\" platingStatus=\"NONPLATED\" plusTol=\"0\" minusTol=\"0\"><Location {loc}/><Xform rotation=\"{}\"/><Oval width=\"{}\" height=\"{}\"/></SlotCavity>",
                deg_trim(self.turn),
                mm_trim(w),
                mm_trim(h)
            ),
        }
    }
}
impl Artwork {
    pub(super) fn profile(&self) -> String {
        let mut s = ipc2581_polygon(&self.rings[0]);
        for ring in &self.rings[1..] {
            s.push_str(&ipc2581_polygon(ring).replace("Polygon", "Cutout"));
        }
        s
    }
    pub(super) fn references(&self, s: &mut String) {
        for name in self.openings.keys().chain(self.marks.keys()) {
            writeln!(s, "    <LayerRef name=\"{name}\"/>").unwrap()
        }
    }
    pub(super) fn layers(&self, s: &mut String) {
        for name in self.openings.keys().chain(self.marks.keys()) {
            let side = if name.starts_with("F.") {
                "TOP"
            } else {
                "BOTTOM"
            };
            let (kind, polarity) = if name.ends_with(".Mask") {
                ("SOLDERMASK", "NEGATIVE")
            } else if name.ends_with(".Paste") {
                ("SOLDERPASTE", "POSITIVE")
            } else {
                ("SILKSCREEN", "POSITIVE")
            };
            writeln!(s,"      <Layer name=\"{name}\" layerFunction=\"{kind}\" side=\"{side}\" polarity=\"{polarity}\"/>").unwrap()
        }
    }
    pub(super) fn features(&self, s: &mut String) {
        if !self.probes.is_empty() {
            s.push_str("        <PhyNetGroup name=\"BARE_BOARD\">\n");
            for (net, ps) in &self.probes {
                writeln!(s, "          <PhyNet name=\"{}\">", xml(net)).unwrap();
                for p in ps {
                    writeln!(s,"            <PhyNetPoint layerRef=\"{}\" {} netNode=\"END\" exposure=\"EXPOSED\" via=\"{}\"/>",xml(&p.layer),xy(p.at),p.via).unwrap()
                }
                s.push_str("          </PhyNet>\n");
            }
            s.push_str("        </PhyNetGroup>\n");
        }
        for (name, holes) in &self.openings {
            writeln!(s, "        <LayerFeature layerRef=\"{name}\"><Set>").unwrap();
            for h in holes {
                writeln!(
                    s,
                    "          <Pad>{}<Location {}/>{}</Pad>",
                    ipc2581_xform(h.turn),
                    xy(h.at),
                    ipc2581_feature(&h.land, &[])
                )
                .unwrap()
            }
            s.push_str("        </Set></LayerFeature>\n");
        }
        for (name, marks) in &self.marks {
            writeln!(s, "        <LayerFeature layerRef=\"{name}\">").unwrap();
            for m in marks {
                s.push_str("          <Set>");
                if let Some(label) = &m.text {
                    write!(
                        s,
                        "<NonstandardAttribute name=\"TEXT\" type=\"STRING\" value=\"{}\"/>",
                        xml(label)
                    )
                    .unwrap()
                }
                for line in &m.lines {
                    writeln!(s,"<Features><Line startX=\"{}\" startY=\"{}\" endX=\"{}\" endY=\"{}\"><LineDesc lineEnd=\"ROUND\" lineWidth=\"{}\"/></Line></Features>",mm_trim(line.from[0]),mm_trim(line.from[1]),mm_trim(line.to[0]),mm_trim(line.to[1]),mm_trim(line.width)).unwrap()
                }
                s.push_str("</Set>\n");
            }
            s.push_str("        </LayerFeature>\n");
        }
    }
}

fn val<'a>(n: &'a Node, k: &str) -> Option<&'a str> {
    n.child(k)?.text(1)
}
fn length(n: &Node, k: &str) -> Result<Option<i64>> {
    n.child(k)
        .map(|n| kicad::mm_to_nm(n.text(1).ok_or_else(|| format!("Missing {k}"))?, k))
        .transpose()
}
fn aperture(pad: &Pad, by: i64, ratio: f64) -> Result<(Pad, Land)> {
    if !ratio.is_finite() || ratio.abs() > 1.0 {
        return Err("paste ratio outside −1 to 1".into());
    }
    let mut p = pad.clone();
    p.size = pad
        .size
        .map(|n| n + 2 * (by + (n as f64 * ratio).round() as i64));
    let [w, h] = p.size;
    if w.min(h) <= 0 || w.max(h) > MAX_COORD {
        return Err(format!("opening {w} × {h} nm cannot be produced"));
    }
    let land = match &pad.shape {
        PadShape::Circle if w == h => Land::Circle { diameter: w },
        PadShape::Rect => Land::Rect { size: p.size },
        PadShape::Oval => Land::Oval { size: p.size },
        PadShape::RoundRect { .. } => {
            let r = (pad.size[0].min(pad.size[1]) as f64 * pad.shape.ratio().unwrap_or(0.25))
                .round() as i64;
            let radius = (r + (w.min(h) - pad.size[0].min(pad.size[1])) / 2).clamp(0, w.min(h) / 2);
            p.shape = PadShape::RoundRect {
                ratio: Some((radius as f64 / w.min(h) as f64).to_string()),
            };
            Land::RoundRect {
                size: p.size,
                radius,
            }
        }
        _ => return Err(format!("unsupported {} opening", pad.shape.name())),
    };
    Ok((p, land))
}

fn tool(h: &BoardHole) -> Area {
    let [w, hgt] = match h.hole {
        DrillHole::Circle(d) => [d, d],
        DrillHole::Oval(s) => s,
    };
    let [x, y] = h.at;
    let [dx, dy] = kicad::rotate(
        if w >= hgt {
            [(w - hgt) / 2, 0]
        } else {
            [0, (hgt - w) / 2]
        },
        h.rotation_mdeg,
    );
    Area::Capsule {
        a: [x - dx, y - dy],
        b: [x + dx, y + dy],
        radius: w.min(hgt) / 2,
    }
}

fn profile(
    physical: &Finished<'_>,
    p: &Process,
    art: &mut Artwork,
    blocks: &mut Vec<String>,
) -> Result<()> {
    let frame = &physical.frame;
    let mut edges = Vec::new();
    for contour in std::iter::once(&frame.outline).chain(&frame.cutouts) {
        if let Some(item) = contour
            .items
            .iter()
            .find(|n| ["arc", "circle", "curve"].iter().any(|k| n.contains(k)))
        {
            return Err(format!(
                "{item} · the routing profile requires straight Edge.Cuts segments"
            ));
        }
        art.rings
            .push(contour.points.iter().copied().map(up).collect());
        for (&a, &b) in contour
            .points
            .iter()
            .zip(contour.points.iter().cycle().skip(1))
        {
            edges.push(Area::Capsule { a, b, radius: 0 });
        }
    }
    let clear = |shape: &Area, space: i64| {
        let point = match shape {
            Area::Disc { center, .. } => *center,
            Area::Capsule { a, .. } => *a,
            Area::Polygon { points } => match points.first() {
                Some(v) => *v,
                None => return false,
            },
        };
        frame.on_board(point)
            && !edges
                .iter()
                .any(|edge| edge.within(shape, space.saturating_sub(1)))
    };
    let mut voids = vec![];
    for (i, h) in frame.holes.iter().enumerate() {
        let bore = tool(h);
        if !clear(&bore, 0) {
            blocks.push(format!(
                "{} · drill crosses the board profile or a cutout",
                h.name
            ))
        }
        if h.plated {
            continue;
        }
        let (diameter, slot) = match h.hole {
            DrillHole::Circle(d) => (d, false),
            DrillHole::Oval([w, h]) => (w.min(h), true),
        };
        if !(p.limits.min_drill..=p.max_drill).contains(&diameter) || (slot && !p.slots) {
            blocks.push(format!(
                "{} · {} cannot cut this {} of {diameter} nm",
                h.name,
                p.name,
                if slot { "slot" } else { "hole" }
            ))
        }
        art.unplated.push(Bore {
            name: format!("NP{} {}", i + 1, h.name),
            at: up(h.at),
            shape: h.hole,
            turn: h.rotation_mdeg,
        });
        voids.push((&h.name, bore));
    }
    let copper = physical.board.pieces(&physical.board.copper_layers())?;
    for piece in &copper {
        for area in &piece.shapes {
            if !clear(area, p.limits.edge) {
                blocks.push(format!(
                    "{:?} · copper crosses the profile or comes within {} nm of an edge or cutout",
                    piece.item, p.limits.edge
                ));
                break;
            }
            if let Some((name, _)) = voids
                .iter()
                .find(|(_, shape)| area.within(shape, p.limits.edge.saturating_sub(1)))
            {
                blocks.push(format!(
                    "{:?} · copper clearance to {name} below {} nm",
                    piece.item, p.limits.edge
                ));
                break;
            }
        }
    }
    Ok(())
}

struct Mask {
    layer: String,
    name: String,
    shapes: Vec<Area>,
}
pub(crate) fn read_art(
    physical: &Finished<'_>,
    p: &Process,
    omit: &BTreeSet<String>,
    blocks: &mut Vec<String>,
) -> Result<Artwork> {
    let mut art = Artwork::default();
    profile(physical, p, &mut art, blocks)?;
    let b = physical.board;
    let source = b.source();
    let root = source.root();
    let setup = root.child("setup").unwrap_or(root);
    let mask = kicad::layout::mask_expansion(b)?;
    let mut masks = vec![];
    markings::read(root, None, &mut art)?;
    for fp in b.placements() {
        let name = fp
            .reference()
            .ok_or_else(|| format!("{} · missing component reference", fp.uuid))?;
        let node = source.node(fp.node).ok_or("Missing footprint source")?;
        let included = fp.footprint.pads.iter().any(|p| p.kind.conducts());
        if included {
            if omit.contains(&fp.uuid) {
                art.omitted.insert(name.to_string());
            }
            let value = fp.footprint.property("Value").unwrap_or_default();
            if art
                .parts
                .insert(
                    name.into(),
                    format!("{} {value}", fp.lib_id).trim().to_owned(),
                )
                .is_some()
            {
                return Err(format!("{} · repeated assembly reference {name}", fp.uuid));
            }
        }
        markings::read(node, Some(fp), &mut art)?;
        for pad in &fp.footprint.pads {
            let pin = format!("{name}.{} ({})", pad.number, source.where_is(pad.node));
            let n = source.node(pad.node).ok_or("Missing pad source")?;
            for key in [
                "padstack",
                "chamfer_ratio",
                "remove_unused_layers",
                "teardrops",
            ] {
                if n.child(key).is_some() && val(n, key) != Some("no") {
                    return Err(format!("{pin} · unsupported pad process {key}"));
                }
            }
            let setting = |key: &str, global: &str| -> Result<i64> {
                Ok(length(n, key)?
                    .or(length(node, key)?)
                    .or(length(setup, global)?)
                    .unwrap_or(0))
            };
            let ratio = val(n, "solder_paste_margin_ratio")
                .or(val(node, "solder_paste_ratio"))
                .or(val(node, "solder_paste_margin_ratio"))
                .or(val(setup, "pad_to_paste_clearance_ratio"))
                .unwrap_or("0")
                .parse::<f64>()
                .map_err(|_| format!("{pin} · invalid paste ratio"))?;
            let m = length(n, "solder_mask_margin")?
                .or(length(node, "solder_mask_margin")?)
                .unwrap_or(mask);
            let at = up(finished::land(fp, pad));
            for face in ["F", "B"] {
                let cu = format!("{face}.Cu");
                for (kind, by, r) in [
                    ("Mask", m, 0.),
                    (
                        "Paste",
                        setting("solder_paste_margin", "pad_to_paste_clearance")?,
                        ratio,
                    ),
                ] {
                    let layer = format!("{face}.{kind}");
                    let all = format!("*.{kind}");
                    if !pad.layers.iter().any(|l| l == &layer || l == &all) {
                        continue;
                    }
                    if kind == "Paste" && (art.omitted.contains(name) || !included) {
                        continue;
                    }
                    let (actual, land) =
                        aperture(pad, by, r).map_err(|e| format!("{pin} · {layer} · {e}"))?;
                    if kind == "Mask" {
                        masks.push(Mask {
                            layer: layer.clone(),
                            name: pin.clone(),
                            shapes: board::pad_shapes(source, fp, &actual)?,
                        });
                        if let Some(net) = fp.nets.get(&pad.number).filter(|s| !s.is_empty())
                            && pad.copper_layers(&b.copper_layers()).contains(&cu)
                        {
                            art.probes.entry(net.clone()).or_default().push(Probe {
                                layer: cu.clone(),
                                at,
                                via: false,
                            });
                        }
                    }
                    art.openings.entry(layer).or_default().push(Opening {
                        at,
                        turn: pad.rotation_mdeg.rem_euclid(360000),
                        land,
                    });
                }
            }
        }
    }
    for via in b.vias() {
        let n = source.node(via.node).ok_or("Missing via source")?;
        for k in ["filling", "capping", "plugging", "covering", "teardrops"] {
            if n.child(k).is_some() && val(n, k) != Some("no") {
                return Err(format!("via {} · unsupported process {k}", via.uuid));
            }
        }
        let span = b.via_span(via, &b.copper_layers())?;
        for (face, key) in [("F", "front"), ("B", "back")] {
            let cu = format!("{face}.Cu");
            if !span.contains(&cu) {
                continue;
            }
            let tent = |n: &Node| {
                n.child("tenting")
                    .and_then(|t| val(t, key))
                    .map(str::to_owned)
            };
            let flag = tent(n).filter(|v| v != "inherit").or_else(|| tent(setup));
            match flag.as_deref() {
                Some("yes" | "true" | "1") | None => continue,
                Some("no" | "false" | "0") => (),
                Some(other) => {
                    return Err(format!("via {} · unknown {key} tenting {other}", via.uuid));
                }
            }
            let diameter = via.size + 2 * mask;
            if !(1..=MAX_COORD).contains(&diameter) {
                return Err(format!("via {} · invalid mask opening", via.uuid));
            }
            let layer = format!("{face}.Mask");
            masks.push(Mask {
                layer: layer.clone(),
                name: via.uuid.clone(),
                shapes: vec![Area::Disc {
                    center: via.at,
                    radius: diameter / 2,
                }],
            });
            art.openings.entry(layer).or_default().push(Opening {
                at: up(via.at),
                turn: 0,
                land: Land::Circle { diameter },
            });
            if let Some(net) = via.net.as_ref().filter(|s| !s.is_empty()) {
                art.probes.entry(net.clone()).or_default().push(Probe {
                    layer: cu,
                    at: up(via.at),
                    via: true,
                });
            }
        }
    }
    // Apply the actual expanded geometry, including local overrides, per face.
    if p.min_mask_web > 0 {
        for (i, a) in masks.iter().enumerate() {
            for b in &masks[..i] {
                if a.layer == b.layer
                    && a.shapes
                        .iter()
                        .any(|x| b.shapes.iter().any(|y| x.within(y, p.min_mask_web - 1)))
                {
                    blocks.push(format!(
                        "{} · {} and {} on {} leave less than {} nm of mask",
                        p.name, a.name, b.name, a.layer, p.min_mask_web
                    ))
                }
            }
        }
    }
    Ok(art)
}

/// The electrical check and the native geometry check for the same board.
/// The electrical design alone has neither its contour nor unplated drills.
pub struct Inspection {
    pub doc: Document,
    pub rules: process::Checked,
    /// Process findings on the actual edges, drills, apertures and markings.
    pub native: Vec<String>,
    layers: Layers,
    art: Artwork,
}

/// Evaluate the selected process without constructing a delivery. The board
/// panel, publication and independent recipient all use these same checks.
pub fn inspect(
    physical: &Finished<'_>,
    p: &Process,
    constraints: &Constraints,
    omit: &BTreeSet<String>,
) -> Result<Inspection> {
    let layout = physical.electrical()?;
    let doc = Document::new(1, layout.design)?;
    let mut blocks = vec![];
    let art = read_art(physical, p, omit, &mut blocks)?;
    let checked = process::check(
        &doc,
        &process::Board {
            layers: &layout.layers,
            stack: &physical.stack,
            mask_expansion: kicad::layout::mask_expansion(physical.board)?,
            constraints,
        },
        p,
        &[],
    )?;
    Ok(Inspection { doc, rules: checked, native: blocks, layers: layout.layers, art })
}

/// Apply the selected manufacturer's limits both before export and when
/// an existing file is received. This step does not construct any XML.
pub(crate) fn checked(
    physical: &Finished<'_>,
    p: &Process,
    constraints: &Constraints,
    omit: &BTreeSet<String>,
) -> Result<(Document, Layers, Artwork, Vec<String>)> {
    let Inspection { doc, rules: checked, native: mut blocks, layers, art } =
        inspect(physical, p, constraints, omit)?;
    blocks.extend(checked.unsupported.into_iter().map(|u| u.what));
    blocks.extend(constraints.unread.iter().cloned());
    for f in checked.report.findings {
        // Native web tests above supersede the global-margin approximation.
        // Circuit completeness is checked separately on the reconstructed islands.
        use crate::rules::Rule;
        if f.waiver.is_none()
            && !matches!(
                f.rule,
                Rule::Mask
                    | Rule::Open
                    | Rule::MissingReference
                    | Rule::MissingSupply
                    | Rule::RequiredPin
                    | Rule::ConflictingDrivers
            )
        {
            blocks.push(format!(
                "{} · {:?} at {:?} nm · {:?}, measured {:?} nm, limit {:?} nm",
                p.name, f.rule, f.location, f.objects, f.measured_nm, f.limit_nm
            ))
        }
    }
    Ok((doc, layers, art, blocks))
}

/// Prepare and independently read one job while all native sources are borrowed.
/// The rectangular projection supplies only the electrical items. Routing,
/// openings, drill keepaways and geometry in the output use the native frame.
pub fn prepare(
    physical: &Finished<'_>,
    p: &Process,
    constraints: &Constraints,
    omit: &BTreeSet<String>,
) -> Result<Job> {
    let (doc, layers, art, blocks) = checked(physical, p, constraints, omit)?;
    let xml = ipc_stack(
        &doc,
        doc.revision(),
        &layers,
        &physical.construction,
        Some(&art),
    )?;
    crate::fabrication_review::shop::compare(&xml, &art, physical, &doc)?;
    Ok(Job { xml, blocks })
}
