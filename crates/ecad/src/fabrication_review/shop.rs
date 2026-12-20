//! Independent decoding of the workshop subset, using the bounded XML scanner.
use super::*;
use crate::{
    Land as Primitive,
    fabrication::shop::{Artwork, Mark, Opening, Probe, Stroke},
    kicad::{finished::Finished, footprint::DrillHole},
};

fn attr<'a>(n: &'a Node, key: &str) -> Result<&'a str> {
    n.attr(key)
        .ok_or_else(|| format!("{} has no {key}", n.name))
}
fn kids<'a>(nodes: &'a [Node], n: &'a Node) -> impl Iterator<Item = &'a Node> {
    n.children.iter().map(|i| &nodes[*i])
}
fn single<'a>(mut it: impl Iterator<Item = &'a Node>, tag: &str) -> Result<&'a Node> {
    let n = it.next().ok_or_else(|| format!("Missing {tag}"))?;
    if it.next().is_some() {
        return Err(format!("Repeated {tag}"));
    }
    Ok(n)
}
fn nm(n: &Node, k: &str) -> Result<i64> {
    xml_nm(attr(n, k)?)
}
fn xy(n: &Node) -> Result<Point> {
    Ok([nm(n, "x")?, nm(n, "y")?])
}
fn locate(nodes: &[Node], n: &Node) -> Result<Point> {
    xy(single(
        kids(nodes, n).filter(|c| c.name == "Location"),
        "Location",
    )?)
}
fn profile(nodes: &[Node]) -> Result<Vec<Vec<Point>>> {
    let mut rings = vec![];
    for (index, c) in kids(nodes, single(named(nodes, "Profile"), "Profile")?).enumerate() {
        if c.name != if index == 0 { "Polygon" } else { "Cutout" } {
            return Err(format!("Unknown profile path {}", c.name));
        }
        let mut points = vec![];
        for step in kids(nodes, c) {
            if step.name
                != if points.is_empty() {
                    "PolyBegin"
                } else {
                    "PolyStepSegment"
                }
            {
                return Err("Unsupported profile segment".into());
            }
            points.push(xy(step)?)
        }
        if points.len() < 4 || points.last() != points.first() {
            return Err("Open profile or cutout".into());
        }
        points.pop();
        rings.push(points)
    }
    Ok(rings)
}
fn opening(nodes: &[Node], n: &Node) -> Result<Opening> {
    if n.name != "Pad" {
        return Err(format!("Unsupported opening {}", n.name));
    }
    let at = locate(nodes, n)?;
    let mut rotation = None;
    let mut shape = None;
    for c in kids(nodes, n) {
        let size = || -> Result<Point> { Ok([nm(c, "width")?, nm(c, "height")?]) };
        let land = match c.name.as_str() {
            "Location" => continue,
            "Xform" if rotation.is_none() && c.attr("mirror").is_none() => {
                rotation = Some(mdeg(attr(c, "rotation")?)?);
                continue;
            }
            "Circle" => Primitive::Circle {
                diameter: nm(c, "diameter")?,
            },
            "RectCenter" => Primitive::Rect { size: size()? },
            "Oval" => Primitive::Oval { size: size()? },
            "RectRound"
                if ["upperLeft", "upperRight", "lowerLeft", "lowerRight"]
                    .iter()
                    .all(|k| c.attr(k) == Some("true")) =>
            {
                Primitive::RoundRect {
                    size: size()?,
                    radius: nm(c, "radius")?,
                }
            }
            tag => return Err(format!("Unsupported opening primitive {tag}")),
        };
        if shape.replace(land).is_some() {
            return Err("Multiple primitives in one opening".into());
        }
    }
    Ok(Opening {
        at,
        turn: rotation.unwrap_or_default(),
        land: shape.ok_or("Missing opening shape")?,
    })
}
fn artwork(nodes: &[Node], expected: &Artwork) -> Result<()> {
    if profile(nodes)? != expected.rings {
        return Err("Delivered profile or cutout differs from Edge.Cuts".into());
    }
    let mut openings = BTreeMap::new();
    let mut marks = BTreeMap::new();
    for layer in named(nodes, "Layer") {
        let name = attr(layer, "name")?;
        let kind = attr(layer, "layerFunction")?;
        if !matches!(kind, "SOLDERMASK" | "SOLDERPASTE" | "SILKSCREEN") {
            continue;
        }
        let suffix = match kind {
            "SOLDERMASK" => ".Mask",
            "SOLDERPASTE" => ".Paste",
            _ => ".SilkS",
        };
        let side = if name.starts_with("F.") {
            "TOP"
        } else {
            "BOTTOM"
        };
        let polarity = if kind == "SOLDERMASK" {
            "NEGATIVE"
        } else {
            "POSITIVE"
        };
        if !(name.ends_with(suffix) || kind == "SILKSCREEN" && name.ends_with(".Silkscreen"))
            || attr(layer, "side")? != side
            || attr(layer, "polarity")? != polarity
        {
            return Err(format!("{name} · process layer, side or polarity changed"));
        }
        let f = single(
            named(nodes, "LayerFeature").filter(|n| n.attr("layerRef") == Some(name)),
            name,
        )?;
        for set in kids(nodes, f) {
            if set.name != "Set" {
                return Err(format!("{name} · expected feature set"));
            }
            if kind != "SILKSCREEN" {
                let v = kids(nodes, set)
                    .map(|n| opening(nodes, n))
                    .collect::<Result<Vec<_>>>()?;
                if openings.insert(name.to_string(), v).is_some() {
                    return Err(format!("Duplicate opening layer {name}"));
                }
                continue;
            }
            let mut mark = Mark {
                text: None,
                lines: vec![],
            };
            for child in kids(nodes, set) {
                if child.name == "NonstandardAttribute"
                    && child.attr("name") == Some("TEXT")
                    && mark.text.is_none()
                {
                    mark.text = Some(attr(child, "value")?.to_owned());
                    continue;
                }
                let line = single(kids(nodes, child), "line")?;
                let desc = single(kids(nodes, line), "width")?;
                if child.name != "Features"
                    || line.name != "Line"
                    || desc.name != "LineDesc"
                    || desc.attr("lineEnd") != Some("ROUND")
                {
                    return Err(format!("{name} · unsupported stroke"));
                }
                mark.lines.push(Stroke {
                    from: [nm(line, "startX")?, nm(line, "startY")?],
                    to: [nm(line, "endX")?, nm(line, "endY")?],
                    width: nm(desc, "lineWidth")?,
                });
            }
            marks
                .entry(name.to_string())
                .or_insert_with(Vec::new)
                .push(mark);
        }
    }
    if openings != expected.openings {
        return Err("Delivered mask or paste openings differ from the approved pads".into());
    }
    if marks != expected.marks {
        return Err("Marking strokes, side or text changed".into());
    }
    let mut probes = BTreeMap::new();
    for net in named(nodes, "PhyNet") {
        let list = kids(nodes, net)
            .map(|n| {
                if n.name != "PhyNetPoint" || attr(n, "exposure")? != "EXPOSED" {
                    return Err("Unexpected test point or coverage".into());
                }
                Ok(Probe {
                    at: xy(n)?,
                    layer: attr(n, "layerRef")?.into(),
                    via: attr(n, "via")?.parse().map_err(|_| "Unknown via flag")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if probes
            .insert(attr(net, "name")?.to_string(), list)
            .is_some()
        {
            return Err("Duplicate test network".into());
        }
    }
    if probes != expected.probes {
        return Err("Bare board test access changed".into());
    }
    Ok(())
}

fn assembly(nodes: &[Node], art: &Artwork, doc: &Document) -> Result<()> {
    let mut parts = BTreeMap::new();
    for row in named(nodes, "BomItem") {
        let mut fitted = 0;
        for r in kids(nodes, row).filter(|n| n.name == "RefDes") {
            let name = attr(r, "name")?;
            let populate = attr(r, "populate")?
                .parse::<bool>()
                .map_err(|_| "Invalid population flag")?;
            if populate == art.omitted.contains(name)
                || parts
                    .insert(
                        name.to_string(),
                        attr(row, "OEMDesignNumberRef")?.to_owned(),
                    )
                    .is_some()
            {
                return Err(format!(
                    "{name} · incorrect population or duplicate reference"
                ));
            }
            fitted += usize::from(populate);
        }
        if attr(row, "quantity")?.parse::<usize>() != Ok(fitted) {
            return Err("Assembly quantity mismatch".into());
        }
    }
    if parts != art.parts {
        return Err("Assembly list differs from the approved revision".into());
    }
    let mut placed = BTreeSet::new();
    for c in named(nodes, "Component") {
        let name = attr(c, "refDes")?;
        let i = doc
            .design()
            .instances
            .values()
            .find(|i| i.label == name)
            .ok_or_else(|| format!("Unexpected component {name}"))?;
        let mirrored =
            kids(nodes, c).any(|n| n.name == "Xform" && n.attr("mirror") == Some("true"));
        if i.mirrored != mirrored
            || locate(nodes, c)? != [i.board_at[0], -i.board_at[1]]
            || attr(c, "part")? != parts[name]
            || !placed.insert(name)
        {
            return Err(format!(
                "{name} · placement origin, handedness or part differs"
            ));
        }
    }
    if parts.len() != placed.len() {
        return Err("Missing placement".into());
    }
    Ok(())
}

pub(crate) fn compare(
    xml: &str,
    art: &Artwork,
    physical: &Finished<'_>,
    doc: &Document,
) -> Result<()> {
    check_stack(xml, &physical.construction)?;
    let limits = ReadLimits::default();
    let nodes = scan(xml, &limits)?;
    artwork(&nodes, art)?;
    assembly(&nodes, art, doc)?;
    let mut back = readback_ipc2581(xml, limits)?;
    let mut drills = back.drills.clone();
    for h in &physical.frame.holes {
        let at = [h.at[0], -h.at[1]];
        let from = h.layers.first().map_or("F.Cu", String::as_str);
        let to = h.layers.last().map_or("B.Cu", String::as_str);
        let index = drills
            .iter()
            .position(|(pt, hole, plated, a, b)| {
                let same = match h.hole {
                    DrillHole::Circle(d) => !hole.routed() && hole.drill() == d,
                    DrillHole::Oval([w, h]) => match hole {
                        Hole::Slot { size: [a, b], .. } => {
                            w.min(h) == *a.min(b) && w.max(h) == *a.max(b)
                        }
                        Hole::Round { diameter } => w == h && w == *diameter,
                        _ => false,
                    },
                };
                *pt == at && *plated == h.plated && from == a && to == b && same
            })
            .ok_or_else(|| {
                format!(
                    "{} · drill centre, diameter, plating or span changed",
                    h.name
                )
            })?;
        drills.swap_remove(index);
    }
    if !drills.is_empty() {
        return Err("Unexpected drills".into());
    }
    for h in &art.unplated {
        if let DrillHole::Oval(size) = h.shape {
            let k = back
                .slots
                .iter()
                .position(|(name, at, s, angle)| {
                    name == &h.name && at == &h.at && *s == size && *angle == h.turn
                })
                .ok_or_else(|| format!("{} · slot orientation changed", h.name))?;
            back.slots.remove(k);
        }
    }
    let problems = review(&back, doc, false, false);
    if !problems.is_empty() {
        return Err(problems
            .into_iter()
            .map(|b| b.reason)
            .collect::<Vec<_>>()
            .join(" · "));
    }
    Ok(())
}

/// Compare a received delivery without calling the exporter. Use the same
/// occurrence omissions and shop profile that the released revision records.
pub fn received(
    xml: &str,
    physical: &Finished<'_>,
    process: &crate::rules::process::Process,
    omit: &BTreeSet<String>,
) -> Result<()> {
    received_with_constraints(xml, physical, process, &Default::default(), omit)
}

/// Also check any project-specific route, pair and impedance constraints.
pub fn received_with_constraints(
    xml: &str,
    physical: &Finished<'_>,
    process: &crate::rules::process::Process,
    constraints: &crate::rules::pairs::Constraints,
    omit: &BTreeSet<String>,
) -> Result<()> {
    let (doc, _, art, blocks) =
        crate::fabrication::shop::checked(physical, process, constraints, omit)?;
    compare(xml, &art, physical, &doc)?;
    let read = readback_ipc2581(xml, ReadLimits::default())?;
    let mut actual = read.groups;
    actual.sort();
    let board = physical.board;
    let mut expected = board
        .islands()?
        .into_iter()
        .map(|island| {
            island
                .pads
                .iter()
                .filter_map(|pad| {
                    Some(format!(
                        "{}.{}",
                        board.placement(&pad.footprint)?.reference()?,
                        pad.pad
                    ))
                })
                .collect::<BTreeSet<_>>()
        })
        .filter(|group| !group.is_empty())
        .collect::<Vec<_>>();
    expected.sort();
    if expected != actual {
        return Err("Copper islands differ from the accepted board".into());
    }
    if !blocks.is_empty() {
        return Err(blocks.join(" · "));
    }
    Ok(())
}
