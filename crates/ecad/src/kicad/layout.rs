//! A KiCad board read as the one [`Design`] that Board routing, Board rules and Board fabrication
//! work from.
//!
//! **Frame.** A board point is the number KiCad stores: x right and y **down**, the upper left
//! corner of the board view near (0, 0). Nothing is reflected on the way in, so J1.2 of the
//! divider reads `[10_000_000, 7_540_000]` exactly. Every manufacturing format states the same
//! board with y up, which is why [`crate::fabrication`] writes −y; KiCad's own exports do the
//! same (`kicad-cli` 10.0.3 writes J1.1 of the divider at `X10000000Y-5000000` in its Gerber,
//! `X10.0Y-5.0` in its drill file and `Y-001969` in IPC-D-356).
//!
//! **Angles.** KiCad turns a point by `x' = x cos θ + y sin θ`, `y' = y cos θ − x sin θ` on those
//! y-down numbers ([`crate::kicad::rotate`]), which is counter-clockwise as the board is seen
//! from above. A [`crate::Instance`] turns by `x' = x cos θ − y sin θ`, `y' = x sin θ + y cos θ`
//! on the same numbers. The two agree when the design angle is the KiCad angle negated, so a
//! placement at θ and a pad at φ inside it read as `rotation_mdeg = −θ` and a land turned −φ.
//!
//! **What KiCad stores.** Measured with `kicad-cli pcb export gerbers` and `drill` on boards
//! built for the purpose, not assumed:
//! - A pad's `(at x y φ)` inside a board footprint is its position in the footprint's own
//!   unturned frame and its orientation **on the board**: a pad written without an angle in a
//!   footprint at 30° is flashed unturned. Its angle inside the footprint is φ − θ.
//! - A back-side footprint is stored with its contents already flipped about the x axis: its
//!   pads and offsets have their y negated and its layers name the back. The package this
//!   reader builds is the front-side one, so it flips them back and sets `mirrored`.
//! - `(drill d (offset ox oy))` moves the **copper** off the pad position, which stays the
//!   hole's centre: the hole is drilled at `(at …)` and the land is flashed at `(at …)` plus the
//!   offset turned by the pad's angle. A [`crate::Terminal`] places its land and states the hole
//!   relative to it, so the hole offset it carries is the KiCad offset negated.
//!
//! Anything this reader cannot carry into a design — an arc track, a custom pad, an unplated or
//! unnumbered pad, a repeated pad number, a non-rectangular outline — refuses the board with the
//! object named, rather than leaving it out of the copper the review checks. The outline is the
//! board's accepted one ([`crate::kicad::frame`]), shared with the assembly and manufacturing.
use crate::kicad::board::BoardFile;
use crate::kicad::footprint::{DrillHole, Pad, PadKind, PadShape};
use crate::kicad::frame;
use crate::kicad::rotate;
use crate::kicad::sexpr::Node;
use crate::routing::Layers;
use crate::rules::stack::{FR4_PERMITTIVITY, Ply, Stack};
use crate::{
    Board, Copper, Design, Hole, Id, Instance, Land, LayerSet, Module, Net, Part, Pin, Point,
    Result, Role, Shape, Side, Terminal,
};
use std::collections::BTreeMap;

/// A KiCad board as a design, with the copper stack it stands on and the identities that tie
/// the two together.
#[derive(Clone, Debug)]
pub struct Layout {
    pub design: Design,
    /// The copper stack from the front face down, with the span of every item that does not
    /// reach the face its shape implies: an inner-layer track, a blind or buried via.
    pub layers: Layers,
    /// The design occurrence of each placement, by placement UUID.
    pub placements: BTreeMap<String, Id>,
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

/// A turn in `[0, 360_000)` thousandths of a degree.
fn normal(mdeg: i32) -> i32 {
    mdeg.rem_euclid(360_000)
}

/// One pad as a terminal of the front-side package. `theta` is the placement's stored angle and
/// `back` whether KiCad stored the footprint flipped.
fn terminal(pad: &Pad, theta: i32, back: bool, whence: &str) -> Result<Terminal> {
    let refuse =
        |why: &str| -> Result<Terminal> { Err(format!("{whence} pad {:?}: {why}", pad.number)) };
    match pad.kind {
        PadKind::NpThruHole => return refuse("an unplated hole is not read into a design"),
        PadKind::ThruHole | PadKind::Smd | PadKind::Connect => (),
    }
    if pad.number.is_empty() {
        return refuse("a pad without a number is not read into a design");
    }
    let flip = |p: Point| if back { [p[0], -p[1]] } else { p };
    // The pad's angle inside its footprint, in the stored (already flipped) frame.
    let inside = pad.rotation_mdeg - theta;
    let offset = pad.drill.map_or([0, 0], |d| d.offset);
    // The copper sits at the pad position plus the offset turned with the pad.
    let land_at = add(pad.at, rotate(offset, inside));
    let [w, h] = pad.size;
    let land = match &pad.shape {
        PadShape::Circle => Land::Circle { diameter: w },
        PadShape::Rect => Land::Rect { size: pad.size },
        PadShape::Oval => Land::Oval { size: pad.size },
        PadShape::RoundRect { .. } => {
            let ratio = pad.shape.ratio().unwrap_or(0.25);
            if !(0.0..=0.5).contains(&ratio) {
                return refuse("a rounded rectangle's corner ratio lies in 0 to 0.5");
            }
            Land::RoundRect {
                size: pad.size,
                radius: (w.min(h) as f64 * ratio).round() as i64,
            }
        }
        PadShape::Custom => return refuse("a custom pad is not read into a design"),
    };
    // The hole relative to the land, in the land's own frame of the front-side package.
    let back_to_hole = flip([-offset[0], -offset[1]]);
    let hole = match pad.drill.map(|d| d.hole) {
        None => Hole::None,
        Some(DrillHole::Circle(diameter)) if offset == [0, 0] => Hole::Round { diameter },
        Some(DrillHole::Circle(diameter)) => Hole::Slot {
            size: [diameter, diameter],
            offset: back_to_hole,
        },
        Some(DrillHole::Oval(size)) => Hole::Slot {
            size,
            offset: back_to_hole,
        },
    };
    let named = |suffix: &str| -> Vec<String> {
        pad.layers
            .iter()
            .filter(|l| l.ends_with(suffix))
            .cloned()
            .collect()
    };
    let stored = LayerSet {
        copper: named(".Cu"),
        mask: named(".Mask"),
        paste: named(".Paste"),
    };
    let layers = if back { stored.flipped() } else { stored };
    if !layers.valid() {
        return refuse("the pad names no copper layer");
    }
    let side = layers.side();
    if (side == Side::Both) != hole.through() {
        return refuse("a land with a hole reaches both faces, and one without stands on one");
    }
    Ok(Terminal {
        label: pad.number.clone(),
        pin: pad.number.clone(),
        pad: pad.number.clone(),
        pins: vec![pad.number.clone()],
        role: Role::Passive,
        offset: flip(land_at),
        diameter: land.min_extent(),
        drill: hole.drill(),
        side,
        land,
        hole,
        layers,
        // A KiCad turn is the design turn negated; the flip reverses it once more.
        rotation_mdeg: normal(if back { inside } else { -inside }),
        ..Terminal::default()
    })
}

/// The face and, beyond two layers, the span a one-layer copper item takes on `layers`.
fn face(layers: &Layers, name: &str, whence: &str) -> Result<(Side, Option<(usize, usize)>)> {
    let index = layers
        .index(name)
        .ok_or_else(|| format!("{whence}: layer {name:?} is not a copper layer of this board"))?;
    Ok(if index == 0 {
        (Side::Top, None)
    } else if index == layers.bottom() {
        (Side::Bottom, None)
    } else {
        (Side::Top, Some((index, index)))
    })
}

/// The rectangle the board's accepted outline draws ([`frame::outline`], the same outline 05 and
/// 19 read): one closed contour of four axis-aligned sides and no cutout, whether drawn as one
/// `gr_rect` or as four `gr_line`s in any order. Any other outline is refused, naming the items
/// that draw it.
fn extent(board: &BoardFile) -> Result<(Point, Point)> {
    let (outline, cutouts) = frame::outline(board)?;
    if let Some(cut) = cutouts.first() {
        return Err(format!(
            "the board outline has {} cutout(s), the first drawn by {}; only a rectangular board without cutouts is read into a design",
            cutouts.len(),
            cut.items.join(", ")
        ));
    }
    let [low, high] = outline.extent();
    let n = outline.points.len();
    let corner =
        |p: &Point| (p[0] == low[0] || p[0] == high[0]) && (p[1] == low[1] || p[1] == high[1]);
    let square = (0..n).all(|k| {
        let (a, b) = (outline.points[k], outline.points[(k + 1) % n]);
        a[0] == b[0] || a[1] == b[1]
    });
    if n != 4
        || !square
        || !outline.points.iter().all(corner)
        || low[0] == high[0]
        || low[1] == high[1]
    {
        return Err(format!(
            "the board outline drawn by {} is not a rectangle; only a rectangular board is read into a design",
            outline.items.join(", ")
        ));
    }
    Ok((low, high))
}

/// The board's cross-section from the top face down: KiCad's `(setup (stackup …))` when the
/// board states one, else [`Stack::standard`] for its copper layers. A dielectric KiCad splits
/// into sublayers (`addsublayer`) is one ply here, its thicknesses summed and its permittivity
/// taken in series (`Σt / Σ(t/εr)`); a sublayer without `epsilon_r` is FR-4's. The mask, paste and
/// silk entries carry no copper or dielectric and are passed over. Refused, naming the entry,
/// when a thickness does not read or the stack's copper is not the board's.
pub fn stack(board: &BoardFile) -> Result<Stack> {
    construction(board).map(|(stack, _)| stack)
}

/// The electrical equivalent and the actual manufacturing sequence. Multiple
/// prepreg sublayers in one gap are in series only for the electrical reader.
pub fn construction(board: &BoardFile) -> Result<(Stack, Vec<Ply>)> {
    let source = board.source();
    let Some(&at) = source.find(&["kicad_pcb", "setup", "stackup"]).first() else {
        let mut stack = Stack::standard(&board.copper_layers())?;
        if let Some(text) = source.root().child("general")
            .and_then(|n| n.child("thickness")).and_then(|n| n.text(1))
        {
            let total = crate::kicad::mm_to_nm(text, "finished board thickness")?;
            let mut plies = stack.plies().to_vec();
            let foil = stack.copper().len() as i64 * crate::rules::stack::COPPER;
            let target = total - foil;
            let nominal = stack.thickness() - foil;
            if target <= 0 || nominal <= 0 { return Err("Board thickness leaves no room for insulation".into()); }
            let (mut placed, mut allocated) = (0_i64, 0_i64);
            for ply in &mut plies {
                if let Ply::Dielectric { thickness, .. } = ply {
                    placed += *thickness;
                    let next = (i128::from(target) * i128::from(placed) / i128::from(nominal)) as i64;
                    *thickness = next - allocated;
                    allocated = next;
                }
            }
            stack = Stack::new(plies)?;
        }
        let sequence = stack.plies().to_vec();
        return Ok((stack, sequence));
    };
    let mut sequence = Vec::new();
    let whence = source.where_is(at);
    let node = source
        .node(at)
        .ok_or_else(|| format!("{whence}: lost stackup"))?;
    let mut plies: Vec<Ply> = Vec::new();
    for layer in node.children("layer") {
        let name = layer
            .text(1)
            .ok_or_else(|| format!("{whence}: a stackup layer has no name"))?;
        let kind = layer.child("type").and_then(|t| t.text(1)).unwrap_or("");
        let length = |item: &Node| -> Result<i64> {
            let text = item
                .text(1)
                .ok_or_else(|| format!("{whence}: {name} has a thickness without a value"))?;
            crate::kicad::mm_to_nm(text, &format!("{whence}: {name} thickness"))
        };
        if name.ends_with(".Cu") {
            let thickness = layer
                .child("thickness")
                .map(length)
                .transpose()?
                .unwrap_or(crate::rules::stack::COPPER);
            let foil = Ply::Copper { name: name.to_owned(), thickness };
            sequence.push(foil.clone());
            plies.push(foil);
            continue;
        }
        if !(matches!(kind, "core" | "prepreg") || name.starts_with("dielectric")) {
            continue;
        }
        // Each sublayer: its thickness, permittivity and material, in file order.
        let mut subs: Vec<(i64, f64, Option<String>)> = vec![(0, FR4_PERMITTIVITY, None)];
        for item in layer.items().iter().skip(2) {
            match item {
                Node::Atom(a) if !a.quoted() && a.text() == "addsublayer" => {
                    subs.push((0, FR4_PERMITTIVITY, None));
                }
                Node::List(_) => {
                    let Some(last) = subs.last_mut() else { continue };
                    match item.head() {
                        Some("thickness") => last.0 = length(item)?,
                        Some("epsilon_r") => {
                            last.1 = item
                                .text(1)
                                .and_then(|t| t.parse::<f64>().ok())
                                .ok_or_else(|| format!("{whence}: {name} epsilon_r does not read"))?;
                        }
                        Some("material") => last.2 = item.text(1).map(str::to_owned),
                        _ => {}
                    }
                }
                Node::Atom(_) => {}
            }
        }
        let mut last_material = "unstated".to_owned();
        for (thickness, permittivity, material) in &subs {
            if *thickness <= 0 || !permittivity.is_finite() || *permittivity < 1. {
                return Err(format!("{whence}: {name} has an invalid dielectric sublayer"));
            }
            if let Some(material) = material { last_material.clone_from(material); }
            sequence.push(Ply::Dielectric {
                kind: if kind.is_empty() { "dielectric" } else { kind }.to_owned(),
                thickness: *thickness,
                material: last_material.clone(),
                permittivity: *permittivity,
            });
        }
        let thickness: i64 = subs.iter().map(|s| s.0).sum();
        let series: f64 = subs.iter().map(|s| s.0 as f64 / s.1).sum();
        if thickness <= 0 || series <= 0.0 {
            return Err(format!("{whence}: {name} has no thickness"));
        }
        let material = subs
            .iter()
            .find_map(|s| s.2.clone())
            .unwrap_or_else(|| "unstated".to_owned());
        let ply = Ply::Dielectric {
            kind: if kind.is_empty() { "dielectric" } else { kind }.to_owned(),
            material,
            thickness,
            permittivity: thickness as f64 / series,
        };
        plies.push(ply);
    }
    let stack = Stack::new(plies).map_err(|why| format!("{whence}: {why}"))?;
    let copper = board.copper_layers();
    if stack.copper() != copper.iter().map(String::as_str).collect::<Vec<_>>() {
        return Err(format!(
            "{whence}: the stackup's copper ({}) is not the board's ({})",
            stack.copper().join(", "),
            copper.join(", ")
        ));
    }
    Ok((stack, sequence))
}

/// How far the board's solder mask openings stand back from their pads' copper:
/// `(setup (pad_to_mask_clearance …))`, 0 when unstated.
pub fn mask_expansion(board: &BoardFile) -> Result<i64> {
    let source = board.source();
    let Some(&at) = source
        .find(&["kicad_pcb", "setup", "pad_to_mask_clearance"])
        .first()
    else {
        return Ok(0);
    };
    let text = source
        .node(at)
        .and_then(|n| n.text(1))
        .ok_or_else(|| format!("{}: pad_to_mask_clearance has no value", source.where_is(at)))?;
    crate::kicad::mm_to_nm(text, "pad_to_mask_clearance")
}

/// Read `board` as one design on its own copper stack, exactly: what the rule check and a
/// delivery read. A board this reader cannot carry whole is refused with the object named.
pub fn design(board: &BoardFile) -> Result<Layout> {
    read(board, true)
}

/// The board's copper as a design for seeing and routing it, where [`design`] would refuse the
/// board's drawn shape: the outline's bounding box stands for its extent, a cutout stays in the
/// frame ([`frame::outline`]), and an unplated pad, which carries no copper, is left out with a
/// placement that has nothing else (a mounting hole). Every copper item is read as [`design`]
/// reads it. For manufacturing this projection must be paired with the native
/// frame and drill checks in [`crate::fabrication::shop`].
pub fn copper(board: &BoardFile) -> Result<Layout> {
    read(board, false)
}

fn read(board: &BoardFile, exact: bool) -> Result<Layout> {
    let mut layers = Layers::stack(board.copper_layers())?;
    let (min, max) = if exact {
        extent(board)?
    } else {
        let [low, high] = frame::outline(board)?.0.extent();
        (low, high)
    };
    let mut parts: BTreeMap<Id, Part> = BTreeMap::new();
    // Identical front-side packages under one library name are one part, as a BOM counts them.
    let mut known: BTreeMap<(String, String), Id> = BTreeMap::new();
    let mut instances = BTreeMap::new();
    let mut placements = BTreeMap::new();
    let mut pins_of: BTreeMap<String, Vec<Pin>> = BTreeMap::new();
    for (index, placement) in board.placements().iter().enumerate() {
        let label = placement
            .reference()
            .filter(|r| !r.trim().is_empty())
            .ok_or_else(|| format!("placement {} has no reference", placement.uuid))?
            .to_owned();
        let whence = format!("placement {label}");
        let back = placement.mirror;
        let mut terminals = BTreeMap::new();
        let mut numbers = BTreeMap::new();
        let mut unplated = 0;
        for pad in &placement.footprint.pads {
            if !exact && matches!(pad.kind, PadKind::NpThruHole) {
                unplated += 1;
                continue;
            }
            let t = terminal(pad, placement.rotation_mdeg, back, &whence)?;
            if numbers.insert(pad.number.clone(), ()).is_some() {
                return Err(format!(
                    "{whence} pad {:?}: a repeated pad number is not read into a design",
                    pad.number
                ));
            }
            terminals.insert(terminals.len() as Id + 1, t);
        }
        if terminals.is_empty() {
            if unplated > 0 {
                continue;
            }
            return Err(format!("{whence} has no pad"));
        }
        let (library, name) = placement
            .lib_id
            .split_once(':')
            .unwrap_or(("board", placement.lib_id.as_str()));
        let part = Part {
            library: if library.is_empty() { "board" } else { library }.to_owned(),
            version: "board".into(),
            symbol: name.to_owned(),
            footprint: name.to_owned(),
            license: "unstated".into(),
            terminals,
        };
        let key = (
            placement.lib_id.clone(),
            serde_json::to_string(&part.terminals).map_err(|e| e.to_string())?,
        );
        let part_id = *known.entry(key).or_insert_with(|| {
            let id = parts.len() as Id + 1;
            parts.insert(id, part.clone());
            id
        });
        let id = index as Id + 1;
        let mut occurrence = Instance::placed(part_id, 1, label, [0, 0], placement.at);
        occurrence.rotation_mdeg = normal(-placement.rotation_mdeg);
        occurrence.mirrored = back;
        occurrence.migrate();
        for (&terminal, t) in &parts[&part_id].terminals {
            if let Some(net) = placement.nets.get(&t.pad).filter(|n| !n.is_empty()) {
                pins_of.entry(net.clone()).or_default().push(Pin {
                    instance: id,
                    terminal,
                });
            }
        }
        instances.insert(id, occurrence);
        placements.insert(placement.uuid.clone(), id);
    }
    // Net names that only copper carries still name a net.
    for name in board
        .segments()
        .iter()
        .map(|s| &s.net)
        .chain(board.vias().iter().map(|v| &v.net))
        .chain(board.zones().iter().map(|z| &z.net))
        .flatten()
        .filter(|n| !n.is_empty())
    {
        pins_of.entry(name.clone()).or_default();
    }
    let mut nets = BTreeMap::new();
    let mut net_ids = BTreeMap::new();
    for (name, pins) in pins_of {
        let id = nets.len() as Id + 1;
        net_ids.insert(name.clone(), id);
        nets.insert(
            id,
            Net {
                name,
                pins: pins.into_iter().collect(),
            },
        );
    }
    let net = |name: &Option<String>, whence: &str| -> Result<Id> {
        name.as_ref()
            .and_then(|n| net_ids.get(n))
            .copied()
            .ok_or_else(|| {
                format!("{whence} has no net; copper without one is not read into a design")
            })
    };
    if let Some(arc) = board.arcs().first() {
        return Err(format!(
            "arc track {} is not read into a design; only straight tracks are",
            arc.uuid
        ));
    }
    let mut copper = BTreeMap::new();
    let mut items: Vec<(Copper, Option<(usize, usize)>)> = Vec::new();
    for s in board.segments() {
        let whence = format!("track {}", s.uuid);
        let (side, span) = face(&layers, &s.layer, &whence)?;
        items.push((
            Copper {
                net: net(&s.net, &whence)?,
                at: s.start,
                shape: Shape::Track {
                    end: s.end,
                    width: s.width,
                    side,
                },
                uuid: Some(s.uuid.clone()),
            },
            span,
        ));
    }
    for v in board.vias() {
        let whence = format!("via {}", v.uuid);
        let mut ends = Vec::new();
        for name in &v.layers {
            ends.push(
                layers
                    .index(name)
                    .ok_or_else(|| format!("{whence}: layer {name:?} is not a copper layer"))?,
            );
        }
        let span = match (ends.iter().min(), ends.iter().max()) {
            (Some(&a), Some(&b)) if (a, b) != (0, layers.bottom()) => Some((a, b)),
            _ => None,
        };
        items.push((
            Copper {
                net: net(&v.net, &whence)?,
                at: v.at,
                shape: Shape::Via {
                    diameter: v.size,
                    drill: v.drill,
                },
                uuid: Some(v.uuid.clone()),
            },
            span,
        ));
    }
    for z in board.zones() {
        for (layer, outline) in &z.polygons {
            let whence = format!("zone {} on {layer}", z.uuid);
            let (side, span) = face(&layers, layer, &whence)?;
            let at = *outline
                .first()
                .ok_or_else(|| format!("{whence}: an empty fill"))?;
            if outline.len() > crate::MAX_OUTLINE {
                return Err(format!(
                    "{whence}: a fill of {} vertices is past the {} vertex region limit",
                    outline.len(),
                    crate::MAX_OUTLINE
                ));
            }
            items.push((
                Copper {
                    net: net(&z.net, &whence)?,
                    at,
                    shape: Shape::Region {
                        outline: outline
                            .iter()
                            .map(|p| [p[0] - at[0], p[1] - at[1]])
                            .collect(),
                        side,
                    },
                    uuid: Some(z.uuid.clone()),
                },
                span,
            ));
        }
    }
    for (item, span) in items {
        let id = copper.len() as Id + 1;
        if let Some(span) = span {
            layers.spans.insert(id, span);
        }
        copper.insert(id, item);
    }
    let design = Design {
        parts,
        instances,
        modules: BTreeMap::from([(
            1,
            Module {
                parent: None,
                ports: BTreeMap::new(),
            },
        )]),
        nets,
        wires: BTreeMap::new(),
        board: Board { min, max, copper },
    };
    design.validate()?;
    Ok(Layout {
        design,
        layers,
        placements,
    })
}
