//! Where a new component starts (Behavior, "In **New component**, start from an empty
//! definition, a family, a local copy or a permitted import.").
//!
//! - **An empty definition** is `New component` itself ([`super::super`]).
//! - **A family** is `Start from family`: the family typed in `Component family` gives the new
//!   variant its interface, parameter definitions, controls and model. A family the editor writes
//!   (Resistor, Linear potentiometer, …) is authored for the typed `Model value` on the typed
//!   `Evaluator`; a family the project already publishes is named by its model, `experiments/<id>.json`
//!   or `<id>`, and selected as it is, exact revision and all. Either way one pin is drawn per
//!   model port, numbered in the model's port order, and linked through that terminal map: only
//!   the package, the ratings and the pin order are left to the variant.
//! - **A local copy** is `Copy library part`: a part of the project's own library (one accepted
//!   from New component, a starting example among them) reopened under a new name as a draft.
//!   The copy is read back from the library files and checked against them before it is kept:
//!   the copy, given its original name, must write the very footprint text and the same symbol
//!   pins and properties the library holds ([`local_copy`]). A part drawn elsewhere, or edited
//!   since, is refused by its first difference, never copied in part.
//! - **A permitted import** is [`super::import`].

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::Identities;
use lince_ecad::kicad::component::{
    BODY_POSE_PROPERTY, BodyPose, ComponentDraft, DrawnPin, LEADS_PROPERTY, LIBRARY, LibraryFiles,
    LimitKind, MODEL_DIGEST_PROPERTY, MODEL_PINS_PROPERTY, MODEL_PROPERTY, ModelLink, Outline,
    PIN_PITCH, PinSide,
    REMOVAL_PROPERTY, SOLID_PROPERTY, SketchedPad, SolidKind, UNUSED_PROPERTY, footprint_of,
    parse_leads, solid_kind,
};
use lince_ecad::kicad::footprint::{DrillHole, FootprintFile, FpGraphic, PadKind, PadShape};
use lince_ecad::kicad::nm_to_mm;
use lince_ecad::kicad::symbol::{ElectricalType, Graphic, Symbol, SymbolLibrary};
use lince_mixed_signal::behavior::{self, Limits};

use super::super::super::{Castle, Shared};
use super::super::{body_extent, field, kicad_files, library_files};
use super::{Authored, Family, author, describe, link};

/// The grid a courtyard is rounded outwards to: the component editor's own 0.01 mm.
const COURTYARD_GRID: i64 = lince_ecad::kicad::component::COURTYARD_GRID;

/// The model a family names: one this editor writes, or one the project already publishes.
fn family_model(
    shared: &Shared,
    family: &str,
    value: &str,
    evaluator: &str,
) -> Result<Authored, String> {
    let named = family.trim();
    let file = if named.starts_with("experiments/") {
        named.to_owned()
    } else {
        format!("experiments/{named}.json")
    };
    let published = shared.session.borrow().bytes_of(&file).map(<[u8]>::to_vec);
    match published {
        Some(bytes) => {
            let definition = behavior::parse(&bytes).map_err(|e| format!("{file}: {e}"))?;
            definition
                .check(&Limits::default())
                .map_err(|e| format!("{file}: {e}"))?;
            Ok(Authored {
                definition,
                bytes,
                file,
            })
        }
        None => Family::parse(family).and_then(|family| author(family, value, evaluator)),
    }
}

/// A new variant `name` (`prefix`) of the family `authored` models: one pin per model port,
/// numbered in port order and named by its port, on the left of a body tall enough for them,
/// linked through that terminal map. No contact is drawn: the package is the variant's own.
pub(crate) fn from_family(
    authored: &Authored,
    name: &str,
    prefix: &str,
) -> Result<ComponentDraft, String> {
    let ports = &authored.definition.ports;
    if ports.is_empty() {
        return Err(format!("{} declares no port to draw a pin for", authored.file));
    }
    let mut draft = ComponentDraft::new(name, prefix)?;
    let pitches = (ports.len() as i64 + 1).max(2);
    draft.draw_body("5.08", &nm_to_mm(pitches * PIN_PITCH))?;
    let mut map = Vec::new();
    for (index, port) in ports.iter().enumerate() {
        let number = (index + 1).to_string();
        draft.add_pin(&number, port, "passive", "left")?;
        map.push(format!("{number}={port}"));
    }
    let linked = link(authored, &draft, &map.join(","))?;
    super::initial_value(&mut draft, authored);
    draft.link_model(Some(linked));
    Ok(draft)
}

/// The side a library pin leaves the body from, by the angle it points into the body.
fn side_of(orientation_mdeg: i32) -> Option<PinSide> {
    PinSide::ALL
        .into_iter()
        .find(|s| s.orientation_mdeg() == orientation_mdeg.rem_euclid(360_000))
}

/// The library part `name` reopened as the draft `copy_as`: its symbol pins, units, alternates
/// and stacked pins, its leads, its pads and the pads left unused, its measured outline, limits,
/// linked solid and that solid's pose, its reserved space and its model link. `extent_of` measures
/// a linked 04 part as the project holds it now. The copy is kept only when, under the original
/// name, it writes exactly the footprint text and the symbol pins and properties the library
/// holds; otherwise the first difference is the refusal.
pub(crate) fn local_copy(
    files: &BTreeMap<String, Vec<u8>>,
    library: &LibraryFiles,
    name: &str,
    copy_as: &str,
    extent_of: &dyn Fn(&str) -> Result<Option<[[i64; 2]; 3]>, String>,
) -> Result<ComponentDraft, String> {
    let typed = name.trim();
    let name = typed
        .strip_prefix(&format!("{LIBRARY}:"))
        .unwrap_or(typed);
    let bytes = files
        .get(&library.symbols)
        .ok_or_else(|| format!("the project has no {} yet: accept a component first", library.symbols))?;
    let symbols = SymbolLibrary::parse(&library.symbols, bytes)?;
    let symbol = symbols.symbol(name).ok_or_else(|| {
        format!(
            "{} has no part {name:?}; it holds {}",
            library.symbols,
            symbols
                .symbols()
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let stated = |key: &str| {
        symbol
            .property(key)
            .map(|p| p.value.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let prefix = stated("Reference").unwrap_or_default();
    let mut draft = ComponentDraft::new(copy_as, &prefix)?;
    draft.nominal = stated("Value").filter(|s| s != name);
    if let Some(device) = stated("Sim.Device") {
        use lince_ecad::kicad::component::Primitive;
        let primitive = match device.as_str() {
            "R" => Primitive::Resistor,
            "V" => Primitive::Voltage,
            "C" => {
                let initial_volts = stated("Sim.Params")
                    .and_then(|s| s.strip_prefix("ic=")?.parse().ok())
                    .ok_or("Missing initial voltage on the capacitor")?;
                Primitive::Capacitor { initial_volts }
            }
            _ => return Err(format!("Cannot reproduce the {device} model")),
        };
        let value = draft.nominal.as_deref().and_then(|s| s.parse().ok())
            .ok_or("Missing device value")?;
        draft.native_device(primitive, value)?;
    }
    if draft.name == name {
        return Err(format!("a copy of {name} needs a name of its own"));
    }

    // The body and the pins, exactly where the library draws them.
    let [start, end] = symbol
        .graphics
        .iter()
        .find_map(|g| match g {
            Graphic::Rectangle { start, end } => Some([*start, *end]),
            _ => None,
        })
        .ok_or_else(|| format!("{name} draws no body rectangle, so it was not drawn in New component"))?;
    draft.body = [(end[0] - start[0]).abs(), (end[1] - start[1]).abs()];
    let [hw, hh] = [draft.body[0] / 2, draft.body[1] / 2];
    let mut seen = BTreeSet::new();
    let pins: Vec<_> = symbol
        .pins
        .iter()
        .filter(|p| seen.insert(p.number.clone()))
        .collect();
    for pin in pins.iter().filter(|p| !p.hidden) {
        let side = side_of(pin.orientation_mdeg).ok_or_else(|| {
            format!("pin {} of {name} points at {} mdeg, off the four sides", pin.number, pin.orientation_mdeg)
        })?;
        let along = match side {
            PinSide::Left | PinSide::Right => hh - pin.at[1],
            PinSide::Top | PinSide::Bottom => pin.at[0] + hw,
        };
        if along < PIN_PITCH || along % PIN_PITCH != 0 {
            return Err(format!(
                "pin {} of {name} is not on a pin place of its body, so it was not drawn in New \
                 component",
                pin.number
            ));
        }
        draft.pins.push(DrawnPin {
            number: pin.number.clone(),
            name: pin.name.clone(),
            electrical: pin.electrical,
            side,
            slot: usize::try_from(along / PIN_PITCH - 1).unwrap_or(0),
            unit: u8::try_from(pin.unit.max(1)).map_err(|_| format!("pin {} has unit {}", pin.number, pin.unit))?,
            stacked_on: None,
            alternates: pin.alternates.clone(),
        });
    }
    for pin in pins.iter().filter(|p| p.hidden) {
        let host = pins
            .iter()
            .find(|h| !h.hidden && h.at == pin.at && h.unit == pin.unit)
            .and_then(|h| draft.pins.iter().find(|d| d.number == h.number))
            .cloned()
            .ok_or_else(|| {
                format!("hidden pin {} of {name} is stacked under no visible pin", pin.number)
            })?;
        if pin.electrical != ElectricalType::Passive {
            return Err(format!(
                "hidden pin {} of {name} is not passive, so it is no stacked pin New component draws",
                pin.number
            ));
        }
        draft.pins.push(DrawnPin {
            number: pin.number.clone(),
            name: host.name.clone(),
            electrical: ElectricalType::Passive,
            side: host.side,
            slot: host.slot,
            unit: host.unit,
            stacked_on: Some(host.number.clone()),
            alternates: Vec::new(),
        });
    }

    // Leads, limits, solid and model, from the symbol's own properties.
    if let Some(text) = stated(LEADS_PROPERTY) {
        draft.leads = parse_leads(&text, &format!("{LEADS_PROPERTY} of {name}"))?;
    }
    for kind in LimitKind::ALL {
        if let Some(text) = stated(kind.key()) {
            draft.set_limit(kind, &text)?;
        }
    }

    // The land pattern, when the part has one.
    let footprint = footprint_of(symbol, &format!("{LIBRARY}:{name}"));
    let footprint_text = if footprint.is_empty() {
        None
    } else {
        let short = footprint
            .strip_prefix(&format!("{LIBRARY}:"))
            .ok_or_else(|| format!("{name} names the footprint {footprint} of another library"))?;
        let file = library.footprint_file(short);
        let bytes = files
            .get(&file)
            .ok_or_else(|| format!("{name} names {footprint}, and the project has no {file}"))?;
        let text = String::from_utf8(bytes.clone()).map_err(|_| format!("{file} is not UTF-8"))?;
        let parsed = FootprintFile::parse(&file, bytes)?;
        let read = parsed.footprint();
        for pad in &read.pads {
            let kind = match pad.kind {
                PadKind::ThruHole | PadKind::Smd => pad.kind,
                other => {
                    return Err(format!("pad {} of {file} is {}, which New component does not draw", pad.number, other.name()));
                }
            };
            let shape = match &pad.shape {
                PadShape::Custom => {
                    return Err(format!("pad {} of {file} is a custom shape, which New component does not draw", pad.number));
                }
                other => other.clone(),
            };
            let drill = match pad.drill {
                None => None,
                Some(d) if d.offset == [0, 0] => match d.hole {
                    DrillHole::Circle(diameter) => Some(diameter),
                    DrillHole::Oval(_) => {
                        return Err(format!("pad {} of {file} has a slot, which New component does not draw", pad.number));
                    }
                },
                Some(_) => {
                    return Err(format!("pad {} of {file} has an offset drill, which New component does not draw", pad.number));
                }
            };
            draft.pads.push(SketchedPad {
                number: pad.number.clone(),
                kind,
                shape,
                at: pad.at,
                size: pad.size,
                drill,
                unused: false,
            });
        }
        let rect = |layer: &str| {
            read.graphics.iter().find_map(|g| match g {
                FpGraphic::Rect { start, end, layer: l, .. } if l == layer => Some([*start, *end]),
                _ => None,
            })
        };
        if let Some([a, b]) = rect("F.Fab") {
            draft.outline = Some(Outline {
                size: [(b[0] - a[0]).abs(), (b[1] - a[1]).abs()],
                centre: [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2],
            });
        }
        if let Some(solid) = stated(SOLID_PROPERTY).or_else(|| model_path(&text)) {
            draft.link_solid(&solid)?;
            pose(&mut draft, &solid, read.property(BODY_POSE_PROPERTY), &text, extent_of)?;
        }
        if let Some(removal) = read.property(REMOVAL_PROPERTY) {
            let court = rect("F.CrtYd").ok_or_else(|| {
                format!("{file} keeps {removal} free above the part but draws no courtyard")
            })?;
            reserve(&mut draft, removal, court)?;
        }
        Some(text)
    };
    if footprint_text.is_none()
        && let Some(solid) = stated(SOLID_PROPERTY)
    {
        draft.link_solid(&solid)?;
    }
    if let Some(unused) = stated(UNUSED_PROPERTY) {
        for pad in unused.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            draft.mark_unused(pad, true)?;
        }
    }
    if let Some(selected) = stated(MODEL_PROPERTY) {
        let (file, revision) = selected
            .split_once('#')
            .ok_or_else(|| format!("{name}'s {MODEL_PROPERTY} {selected:?} is not file#revision"))?;
        let map = stated(MODEL_PINS_PROPERTY).unwrap_or_default();
        let ports = draft.variant_ports(&map)?;
        // The copy keeps the digest the original pinned; a part linked before the pin copies
        // with none, and the bench refuses it until Behavior links it again.
        draft.link_model(Some(ModelLink {
            file: file.to_owned(),
            revision: revision.to_owned(),
            digest: stated(MODEL_DIGEST_PROPERTY).unwrap_or_default(),
            ports,
        }));
    }

    // The copy is a copy only if it writes back what the library holds.
    let mut original = draft.clone();
    original.name = name.to_owned();
    if let Some(text) = &footprint_text {
        let written = original.footprint_text();
        if written != *text {
            let line = written
                .lines()
                .zip(text.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| written.lines().count().min(text.lines().count()));
            return Err(format!(
                "{name}'s footprint differs from what New component writes for it from line {}: \
                 it was drawn elsewhere or edited since, so it is not copied in part",
                line + 1
            ));
        }
    }
    let mut ids = Identities::seeded(name);
    let mut again = SymbolLibrary::blank(&library.symbols)?;
    again.add_symbol(&original.symbol_draft(), &mut ids)?;
    let rewritten = again
        .symbol(name)
        .ok_or_else(|| format!("{name} could not be written back"))?;
    if let Some(why) = symbol_difference(symbol, rewritten) {
        return Err(format!(
            "{name}'s symbol differs from what New component writes for it ({why}): it was drawn \
             elsewhere or edited since, so it is not copied in part"
        ));
    }
    Ok(draft)
}

/// The first difference between a library symbol and the same part written again, if any.
fn symbol_difference(held: &Symbol, written: &Symbol) -> Option<String> {
    let pins = |s: &Symbol| {
        s.pins
            .iter()
            .map(|p| {
                (
                    p.number.clone(),
                    p.name.clone(),
                    p.electrical,
                    p.at,
                    p.orientation_mdeg,
                    p.length,
                    p.hidden,
                    p.unit,
                    p.alternates.clone(),
                )
            })
            .collect::<BTreeSet<_>>()
    };
    let (a, b) = (pins(held), pins(written));
    if let Some(pin) = a.symmetric_difference(&b).next() {
        return Some(format!("pin {}", pin.0));
    }
    let properties = |s: &Symbol| {
        s.properties
            .iter()
            .map(|p| (p.key.clone(), p.value.clone()))
            .collect::<BTreeSet<_>>()
    };
    let (a, b) = (properties(held), properties(written));
    a.symmetric_difference(&b)
        .next()
        .map(|(key, value)| format!("property {key} {value:?}"))
}

/// The STEP file a footprint names as its 3D model, as a project path.
fn model_path(text: &str) -> Option<String> {
    let rest = &text[text.find("(model \"${KIPRJMOD}/../")? + "(model \"${KIPRJMOD}/../".len()..];
    let path = &rest[..rest.find('"')?];
    (solid_kind(path) == Some(SolidKind::Step)).then(|| path.to_owned())
}

/// The numbers after `head` in `text`, up to the closing parenthesis: `(offset (xyz 1 2 3))`.
fn numbers_after<'a>(text: &'a str, head: &str) -> Option<Vec<&'a str>> {
    let rest = &text[text.find(head)? + head.len()..];
    Some(rest[..rest.find(')')?].split_whitespace().collect())
}

/// Align the linked solid again exactly as the footprint records it: a 04 part's pose from
/// [`BODY_POSE_PROPERTY`], measured as the project holds it now; a STEP model's from KiCad's own
/// `model` offset (y up) and turn.
fn pose(
    draft: &mut ComponentDraft,
    solid: &str,
    recorded: Option<&str>,
    text: &str,
    extent_of: &dyn Fn(&str) -> Result<Option<[[i64; 2]; 3]>, String>,
) -> Result<(), String> {
    match solid_kind(solid) {
        Some(SolidKind::Part) => {
            let Some(recorded) = recorded else {
                return Ok(());
            };
            // `x 0 y 2.54 z 0 mm, turn 90`
            let words: Vec<&str> = recorded
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|w| !w.is_empty())
                .collect();
            let [_, x, _, y, _, z, _, _, turn] = words.as_slice() else {
                return Err(format!("{BODY_POSE_PROPERTY} {recorded:?} is not x _ y _ z _ mm, turn _"));
            };
            let extent = extent_of(solid)?;
            draft.align_body(extent, x, y, z, turn)?;
        }
        Some(SolidKind::Step) => {
            let (Some(offset), Some(rotate)) = (
                numbers_after(text, "(offset (xyz "),
                numbers_after(text, "(rotate (xyz "),
            ) else {
                return Ok(());
            };
            let ([x, y, z], [_, _, turn]) = (offset.as_slice(), rotate.as_slice()) else {
                return Err(format!("{solid}'s model offset or turn is not three numbers"));
            };
            let y = match y.strip_prefix('-') {
                Some(positive) => positive.to_owned(),
                None if *y == "0" => "0".to_owned(),
                None => format!("-{y}"),
            };
            draft.align_body(None, x, &y, z, turn)?;
        }
        None => return Err(format!("{solid} is no solid New component links")),
    }
    Ok(())
}

/// Reserve the space the footprint records: the removal height as written and the clearance that
/// grows the lands, outline and body to the drawn courtyard `court`, rounded as the editor rounds.
fn reserve(draft: &mut ComponentDraft, removal: &str, court: [[i64; 2]; 2]) -> Result<(), String> {
    let removal = removal.trim().trim_end_matches("mm").trim().to_owned();
    let mut boxes: Vec<[[i64; 2]; 2]> = draft.pads.iter().map(SketchedPad::extent).collect();
    boxes.extend(draft.outline.as_ref().map(Outline::extent));
    boxes.extend(draft.pose.as_ref().and_then(BodyPose::footprint));
    let (Some(lo), Some(hi)) = (
        boxes.iter().map(|b| b[0]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])]),
        boxes.iter().map(|b| b[1]).reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])]),
    ) else {
        return Err("a courtyard is drawn around nothing".to_owned());
    };
    let [a, b] = court;
    let gap = [lo[0] - a[0].min(b[0]), lo[1] - a[1].min(b[1]), a[0].max(b[0]) - hi[0], a[1].max(b[1]) - hi[1]]
        .into_iter()
        .min()
        .unwrap_or(0)
        .max(0);
    let wanted = [
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    ];
    for clearance in [gap.div_euclid(COURTYARD_GRID) * COURTYARD_GRID, gap] {
        draft.reserve_space(&nm_to_mm(clearance), &removal)?;
        if draft.courtyard() == Some(wanted) {
            return Ok(());
        }
    }
    Err(format!(
        "no clearance grows the part to its courtyard ({}, {})–({}, {}) mm",
        nm_to_mm(wanted[0][0]),
        nm_to_mm(wanted[0][1]),
        nm_to_mm(wanted[1][0]),
        nm_to_mm(wanted[1][1])
    ))
}

/// Open `draft` (with `model`, when it has one) in the editor, as the component being drawn.
fn open(shared: &Shared, draft: ComponentDraft, model: Option<Authored>) {
    let library = &shared.work.library;
    *library.component.borrow_mut() = Some(draft);
    library.previewed.borrow_mut().take();
    library.composer.take();
    *library.model.borrow_mut() = model;
    library.refused.borrow_mut().take();
    library.terminal.borrow_mut().take();
}

/// `Start from family` and `Copy library part`.
pub(crate) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    [family_field, value_field, evaluator_field]: [NodeIdx; 3],
) {
    let row = look::wrap_row(w, section);
    let variant = field(w, row, "Variant name", "R_Variant", 150.);
    let prefix = field(w, row, "Variant prefix", "R", 60.);
    {
        let v = view.clone();
        look::button(w, row, "Start from family", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [family, value, evaluator, name, prefix] =
                [family_field, value_field, evaluator_field, variant, prefix]
                    .map(|f| look::field_text(w, f));
            let started = family_model(&shared, &family, &value, &evaluator).and_then(|authored| {
                let draft = from_family(&authored, &name, &prefix)?;
                Ok((draft, authored))
            });
            match started {
                Ok((draft, authored)) => {
                    let said = format!(
                        "{} opened as a new variant of {}: {} pin(s), one per model port, linked \
                         through {}. {} · Draw its package (leads for a breadboard, pads for a \
                         board), its ratings and its pin order; Publish revision and Accept library \
                         edit keep it.",
                        draft.name,
                        authored.definition.interface,
                        draft.pins.len(),
                        draft.model.as_ref().map(ModelLink::map_text).unwrap_or_default(),
                        describe(&authored)
                    );
                    open(&shared, draft, Some(authored));
                    shared.changed(w);
                    v.say(w, said);
                }
                Err(why) => v.say(w, format!("Refused: {why}. The draft is kept as it was.")),
            }
        });
    }
    let row = look::wrap_row(w, section);
    let source = field(w, row, "Copy from", "J1_Test", 150.);
    let copy_as = field(w, row, "Copy as", "J1_Copy", 150.);
    let v = view.clone();
    look::button(w, row, "Copy library part", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let [source, copy_as] = [source, copy_as].map(|f| look::field_text(w, f));
        let copied = library_files(&shared).and_then(|library| {
            let extent = |path: &str| body_extent(&shared, path);
            local_copy(&kicad_files(&shared), &library, &source, &copy_as, &extent)
        });
        match copied {
            Ok(draft) => {
                let said = format!(
                    "{} opened as a local copy of {}: {} pin(s), {} lead(s), {} pad(s){}. It is a \
                     new part: change it here, and Accept library edit adds it beside the original.",
                    draft.name,
                    source.trim(),
                    draft.pins.len(),
                    draft.leads.len(),
                    draft.pads.len(),
                    draft
                        .model
                        .as_ref()
                        .map(|m| format!(", selecting {} revision {}", m.file, m.revision))
                        .unwrap_or_default()
                );
                // Opening a copy never re-runs a model. Bring its exact reviewed
                // bytes into the editor when available, preserving unsupported
                // links as inspectable parts even when graph editing is refused.
                let selected = draft.model.as_ref().map(|pinned| {
                    let authored = family_model(&shared, &pinned.file, "", "")?;
                    if link(&authored, &draft, &pinned.map_text())? != *pinned {
                        return Err(format!("{} does not match the selected model", pinned.file));
                    }
                    Ok(authored)
                }).transpose();
                let (model, said) = match selected {
                    Ok(model) => (model, said),
                    Err(why) => (None, format!("{said} · Model unavailable for editing · {why}")),
                };
                open(&shared, draft, model);
                shared.changed(w);
                v.say(w, said);
            }
            Err(why) => v.say(w, format!("Not copied: {why}. The draft is kept as it was.")),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits as PackageLimits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_project::session::Session;

    const ARCHIVE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
    );

    /// The Divider package's KiCad files, by their name inside its KiCad project.
    fn divider_files() -> BTreeMap<String, Vec<u8>> {
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let session = Session::open(&mut archive, PackageLimits::DEFAULT)
            .expect("a project")
            .0;
        session
            .sources()
            .iter()
            .filter_map(|(path, staged)| {
                path.strip_prefix("electronics/")
                    .map(|name| (name.to_owned(), staged.bytes.clone()))
            })
            .collect()
    }

    /// Starting from a family: the potentiometer family draws VIN, SENSE and RET as pins 1 to 3
    /// in the model's own order and links them, so only the package is left; a family the editor
    /// has no model for is refused by name.
    #[test]
    fn a_family_gives_the_variant_its_interface_and_model() {
        let authored =
            author(Family::Potentiometer, "10 kΩ", behavior::EVALUATORS[0]).expect("a model");
        let draft = from_family(&authored, "RV_Panel", "RV").expect("a variant");
        let pins: Vec<(&str, &str)> = draft
            .pins
            .iter()
            .map(|p| (p.number.as_str(), p.name.as_str()))
            .collect();
        assert_eq!(pins, [("1", "VIN"), ("2", "SENSE"), ("3", "RET")]);
        let linked = draft.model.as_ref().expect("linked");
        assert_eq!(linked.map_text(), "1=VIN,2=SENSE,3=RET");
        assert_eq!(linked.file, authored.file);
        assert!(
            draft.findings()[0].starts_with("the package has no contacts"),
            "{:?}",
            draft.findings()
        );
        assert!(Family::parse("Transistor").is_err());
    }

    /// The Divider package's J1_Test was not drawn in New component, and is refused, not copied
    /// in part. Its footprint is the very text New component writes (the footprint writer follows
    /// that Record's layout), so the footprint check passes; its symbol is not: its pins are
    /// 5.08 mm long with their ends at x = 7.62 mm, where New component draws 2.54 mm pins ending
    /// at 5.08 mm on that body, and it names no footprint. The refusal names pin 1, the first
    /// difference. A copy under the original name, and of a part the library lacks, are refused.
    #[test]
    fn a_local_copy_of_a_library_part_writes_back_the_original() {
        let files = divider_files();
        let library = LibraryFiles::resolve(
            files.get("sym-lib-table").map(Vec::as_slice),
            files.get("fp-lib-table").map(Vec::as_slice),
        )
        .expect("the tables resolve");
        let none = |_: &str| -> Result<Option<[[i64; 2]; 3]>, String> { Ok(None) };
        let why = local_copy(&files, &library, "J1_Test", "J1_Copy", &none)
            .expect_err("J1_Test was drawn elsewhere");
        assert!(
            why.starts_with(
                "J1_Test's symbol differs from what New component writes for it (pin 1): it was \
                 drawn elsewhere or edited since"
            ),
            "{why}"
        );
        let same = local_copy(&files, &library, "J1_Test", "J1_Test", &none)
            .expect_err("a copy needs its own name");
        assert!(same.contains("needs a name of its own"), "{same}");
        let absent = local_copy(&files, &library, "J9_Test", "J9_Copy", &none)
            .expect_err("no such part");
        assert!(absent.contains("has no part \"J9_Test\""), "{absent}");
    }

    /// The round trip that must hold for any part New component accepts: a leaded part with two
    /// leads, a limit and a model link, and a land-pattern part with a joined pad, an unused pad,
    /// an outline and reserved space, each accepted into a blank library and copied back field
    /// for field under a new name.
    #[test]
    fn a_part_accepted_from_new_component_copies_back_field_for_field() {
        let mut leaded = ComponentDraft::new("R_Leaded", "R").expect("a draft");
        leaded.draw_body("5.08", "7.62").expect("body");
        leaded.add_pin("1", "A", "passive", "left").expect("pin");
        leaded.add_pin("2", "B", "passive", "left").expect("pin");
        leaded.add_lead("1", "0", "0", "0.6").expect("lead");
        leaded.add_lead("2", "10.16", "0", "0.6").expect("lead");
        leaded.set_limit(LimitKind::Power, "250 mW").expect("limit");
        leaded.link_model(Some(ModelLink {
            file: "experiments/resistor-1000-ohm.json".to_owned(),
            revision: "1".to_owned(),
            digest: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
            ports: vec![("1".into(), "A".into()), ("2".into(), "B".into())],
        }));

        let mut boxed = ComponentDraft::new("U_Boxed", "U").expect("a draft");
        boxed.draw_body("7.62", "10.16").expect("body");
        boxed.add_pin("1", "IN", "input", "left").expect("pin");
        boxed.add_pin("2", "GND", "power_in", "left").expect("pin");
        boxed.add_pin("3", "OUT", "output", "right").expect("pin");
        for (n, x, y) in [("1", "0", "0"), ("2", "0", "2.54"), ("3", "7.62", "0"), ("4", "7.62", "2.54"), ("5", "3.81", "1.27")] {
            boxed
                .add_pad(n, "thru_hole", "circle", x, y, "1.6", "1.6", "0.8")
                .expect("pad");
        }
        boxed.join("5", "2").expect("a second ground pad");
        boxed.mark_unused("4", true).expect("open by design");
        boxed.measure_outline("10", "5", "3.81", "1.27").expect("outline");
        boxed.reserve_space("0.25", "6").expect("reserve");
        assert_eq!(boxed.findings(), Vec::<String>::new());

        // A project with no library tables yet: the library lives where New component puts it.
        let mut files = BTreeMap::new();
        let library = LibraryFiles::resolve(None, None).expect("the default library");
        let mut symbols = SymbolLibrary::blank(&library.symbols).expect("a blank library");
        for draft in [&leaded, &boxed] {
            symbols
                .add_symbol(&draft.symbol_draft(), &mut Identities::seeded(&draft.name))
                .expect("accepted");
        }
        files.insert(library.symbols.clone(), symbols.bytes().to_vec());
        files.insert(
            library.footprint_file(&boxed.name),
            boxed.footprint_text().into_bytes(),
        );

        let none = |_: &str| -> Result<Option<[[i64; 2]; 3]>, String> { Ok(None) };
        for original in [&leaded, &boxed] {
            let copy = local_copy(&files, &library, &original.name, "Copied", &none)
                .unwrap_or_else(|why| panic!("{} copies: {why}", original.name));
            let mut back = copy.clone();
            back.name = original.name.clone();
            assert_eq!(&back, original, "{} comes back field for field", original.name);
        }

        // A footprint edited outside New component is refused, not copied in part.
        let held = String::from_utf8(files[&library.footprint_file("U_Boxed")].clone())
            .expect("UTF-8");
        let measured = format!(
            "Measured outline {} x {} mm",
            nm_to_mm(10_000_000),
            nm_to_mm(5_000_000)
        );
        let edited = held.replace(&measured, "Drawn by hand");
        assert_ne!(edited, held, "the description was edited");
        files.insert(library.footprint_file("U_Boxed"), edited.into_bytes());
        let why = local_copy(&files, &library, "U_Boxed", "Copied", &none)
            .expect_err("an edited footprint");
        assert!(why.contains("drawn elsewhere or edited since"), "{why}");
    }
}
