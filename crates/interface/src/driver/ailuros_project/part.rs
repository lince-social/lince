//! The **Part** editor (Ailuros 04): **New part** adds a native parametric part to the open
//! project, and its feature list is edited here, one previewed change at a time.
//!
//! **The route.** Type a name and press `New part`: the project gains `mechanical/<name>.json`, a
//! feature history holding the part's base datum plane, published as one guarded journal edit
//! (`Edit::Part`), so the project's `Undo` takes it back. Then `Add plane` (an offset above the
//! base), `Choose plane`, `Constrain sketch` (width and depth, centred on the part's axis),
//! `Extrude`, `Cut hole`, `Hold face` (one face at an assembly coordinate) and `Edit dimension`
//! (any parameter of any feature in the list, or a named dimension that drives others).
//!
//! **Nothing is accepted unseen.** Each of those presses only *previews*
//! ([`lince_world::cad::edit::preview`]): `Part preview` names every failed constraint with the
//! features that depend on it, and every dependent mount — each hole and the held face — that the
//! change keeps, moves (in the part's frame and in the assembly frame) or would lose. `Accept
//! change` publishes an acceptable preview and refuses one that fails, so a failed edit leaves the
//! accepted part and its solid exactly as they were. `Discard change` drops the preview.
//!
//! **Dimensioned solid's editing surface, reused.** The same section picture through the part's
//! bore, the same typed dimension fields and the same `Solid properties` line, now driven by the
//! project's own feature history instead of the fixed bracket.
//!
//! **Removing a referenced edge.** `Add chamfer` breaks one vertical edge of the body, so the
//! chamfer references it. `Remove reference` previews the removal of any reference the part shows
//! (`3/edge:left-front`): the preview is not acceptable until every dependent feature has a repair,
//! and `Repair choices` lists them. `Choose repair` (by number or as written) previews the removal
//! again with that repair; `Accept change` saves it, and the project's `Undo` takes it back with
//! every original feature identity, since nothing is renumbered.
//!
//! **Drawing on a plane.** `Start drawing` adds an empty drawing on the chosen plane. Each
//! `Drawing command` — `line 0,0 80,0`, `circle 0,0 r 5`, `arc 0,0 r 5 from 0 to 90`,
//! `trim e2 at 10,0`, a constraint (`distance p1 p2 = width_mm`, `angle e1 e2 = 90 deg`,
//! `tangent e1 e3`, `symmetric p1 p2 about e4`, …), `suppress k3` or `restore k3` — is previewed
//! like any change ([`lince_world::cad::sketch`]). `Part drawing` draws it with every curve and
//! point that can still move in amber and the fixed ones in teal, and `Drawing freedoms` names
//! them. `Drawing geometry` lists the points at their solved positions and the curves through
//! them, and `Drawing constraints` the constraints, by the names commands use. A named dimension
//! (`Edit dimension` with no feature) takes millimetres or degrees. A command that makes the constraints contradict or repeat one another is not acceptable:
//! `Drawing conflict` names the set, `Repair choices` lists the constraints whose suppression
//! repairs it, and `Choose repair` previews the command again with that one suppressed. A
//! suppressed constraint is kept: `restore kN` brings it back, and the project's Undo takes the
//! repair back.
//!
//! **Kernels qualified on the builder's own part.** `Compare kernels` reads the open part's
//! features as a plain plate ([`cad::plain_plate`]), derives the kernel trial and its closed form
//! from them ([`kernels::analytic_of`]) and runs the comparison over the STEP named in `Part STEP`,
//! which every installed kernel worker reads back. Each driver's four release verdicts are shown;
//! a part that is not a plain plate with one central through bore is refused by name, and nothing
//! selects a kernel.
//!
//! **Brackets become parts.** `Migrate bracket` reads a bracket that a Dimensioned solid exported
//! (`Export accepted IFC`, named in `Bracket IFC`) and adds it to the project as the editable part
//! `mechanical/<Part name>.json` ([`bracket::history::carrier`]): lofted, rounded and shelled
//! brackets included, each feature then edited here like any other. `Bracket reference` keeps the
//! analytic bracket as the part's independent reference: while the part still reads as a bracket
//! ([`bracket::history::bracket_of`]) its rebuilt volume is compared with the bracket's closed
//! form; once an edit takes it out of the family, the line says so.
//!
//! **Exchange.** `Import STEP`, `Export STEP` and `Export 3MF` move accepted solids in and out
//! as STEP AP242 and a rechecked 3MF build, each stamped with the part's revision so an edit marks
//! both stale, and keep the record 05 and 07 read ([`exchange`]).
//!
//! **One owner of the bytes.** The source is the session's staged `mechanical/` document; this
//! editor keeps only which part is open, the chosen plane and the pending preview. [`writer`] is
//! the Mechanical discipline's writer the session calls: it re-reads the history, evaluates it and
//! refuses one whose features fail, so no path around the preview can stage a broken part.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::Error;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Staged};
use lince_content::image::ImageFit;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look;
use lince_laboratory::bracket::{self, Sketch};
use lince_laboratory::bracket::kernels::{self, Analytic, Comparison, Shape, Verdict};
use lince_worker::Cancel;
use lince_world::cad::edit::{
    self as part_edit, Change, MountChange, Preview, number, parse_reference, repair_text,
};
use lince_world::cad::history::{self as cad, Built, FeatureId, FeatureKind, History, Parameter};
use lince_world::cad::sketch;

use super::{Castle, Shared, caption, group, object_row, value};

mod exchange;
/// 06's materials; [`materials::material_of`] is the one reading of a region's assignment.
pub(crate) mod materials;
mod solids;
pub(crate) mod loads;

/// The package directory parts live in.
const MECHANICAL: &str = "mechanical/";
/// The section picture's size, the Dimensioned solid's.
const SECTION: [u32; 2] = [256, 96];
/// The drawing picture's size.
const DRAWING: [u32; 2] = [256, 256];

/// What this view's part editor holds besides the project's own bytes.
struct Editor {
    /// The part open here, by its source path. `None` opens the first part of the project.
    part: RefCell<Option<String>>,
    /// The datum plane the next sketch goes on.
    plane: Cell<Option<FeatureId>>,
    /// The change previewed and not yet accepted.
    proposal: RefCell<Option<Proposal>>,
    /// Moves whenever this editor's own state changes, so its lines follow.
    tick: Signal<u64>,
    /// The last kernel comparison's summary, or why it was refused.
    kernels: Signal<Arc<str>>,
    /// The comparison running now, so `Cancel kernel comparison` can stop it.
    comparing: RefCell<Option<Arc<Cancel>>>,
    /// The checkpoints every preview evaluates through, so the features a change leaves alone
    /// are reused ([`cad::Rebuilds`]).
    rebuilds: RefCell<cad::Rebuilds>,
    /// What the last preview evaluated afresh and reused.
    reuse: Signal<Arc<str>>,
}

/// A previewed change and the exact part bytes it was previewed against.
#[derive(Clone)]
struct Proposal {
    path: String,
    base: Vec<u8>,
    preview: Preview,
    /// Whole files published with the part in the same guarded edit: an imported solid under
    /// `mechanical/imports/` that the change's import feature reads ([`exchange`]).
    sources: Vec<(String, Vec<u8>)>,
}

impl Editor {
    fn bump(&self, w: &mut World) {
        let n = w.peek(self.tick).unwrap_or(0);
        w.set(self.tick, n.wrapping_add(1));
    }
}

/// How the Mechanical discipline turns an `Edit::Part` into the bytes of its source.
///
/// Installed on every session this Castle opens. The history is read back, evaluated and written
/// in the one encoding the project registers for `mechanical/`; a history whose features fail is
/// refused with every failure named, and an existing file that is not a feature history (a STEP
/// base solid, an opening) is never overwritten by one.
pub(crate) fn writer(
    edit: &Edit,
    staged: &BTreeMap<String, Staged>,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    fn collect<'a>(edit: &'a Edit, out: &mut Vec<(&'a String, &'a Vec<u8>)>) {
        match edit {
            Edit::Part { path, features } => out.push((path, features)),
            Edit::Batch(each) => {
                for one in each {
                    collect(one, out);
                }
            }
            _ => {}
        }
    }
    let mut parts = Vec::new();
    collect(edit, &mut parts);
    let mut out = BTreeMap::new();
    for (path, features) in parts {
        let Some(name) = path
            .strip_prefix(MECHANICAL)
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            return Err(Error::Refused(format!(
                "{path} is not a part: a part is mechanical/<name>.json"
            )));
        };
        match staged.get(path.as_str()) {
            // A part already in the project keeps the name it was given, whatever it is.
            Some(existing) => {
                cad::from_json(&existing.bytes).map_err(|e| Error::Unsupported {
                    what: path.clone(),
                    reason: format!(
                        "it is not a feature history this editor rewrites ({e}), so it stays \
                         exactly as it is"
                    ),
                })?;
            }
            // A new part's name can never leave `mechanical/`.
            None => {
                cad::path(Path::new(""), name).map_err(|e| Error::Refused(e.to_string()))?;
            }
        }
        let history = cad::from_json(features).map_err(|e| Error::Unsupported {
            what: path.clone(),
            reason: e.to_string(),
        })?;
        if let Err(failures) = cad::evaluate(&history) {
            return Err(Error::Refused(format!(
                "{path} was not changed: {}",
                cad::describe(&failures)
            )));
        }
        out.insert(path.clone(), history.to_json());
    }
    Ok(out)
}

/// The Part group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Part");
    let editor = Rc::new(Editor {
        part: RefCell::default(),
        plane: Cell::new(None),
        proposal: RefCell::default(),
        tick: w.signal(0u64),
        kernels: w.signal(Arc::<str>::from("no comparison run")),
        comparing: RefCell::default(),
        rebuilds: RefCell::new(cad::Rebuilds::new()),
        reuse: w.signal(Arc::<str>::from("no preview evaluated yet")),
    });

    // New part, and which part is open.
    let row = look::wrap_row(w, section);
    caption(w, row, "Part name");
    let name_field = field(w, row, "Part name", "carrier", 150.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "New part", move |w| new_part(w, &v, &e, name_field));
    }
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Edit part", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let name = look::field_text(w, name_field);
            let path = format!("{MECHANICAL}{name}.json");
            let found = shared
                .session
                .borrow()
                .bytes_of(&path)
                .map(|bytes| cad::from_json(bytes).map_err(|e| e.to_string()));
            match found {
                None => v.say(w, format!("This project has no part {path}. Press New part.")),
                Some(Err(why)) => v.say(
                    w,
                    format!("{path} is not a feature history this editor opens: {why}"),
                ),
                Some(Ok(history)) => {
                    *e.part.borrow_mut() = Some(path.clone());
                    e.plane.set(first_plane(&history));
                    e.proposal.borrow_mut().take();
                    e.bump(w);
                    select(w, &shared, &path);
                    v.say(w, format!("Editing {path} · {}", features_text(&history)));
                }
            }
        });
    }

    // An existing bracket, migrated into the project as an editable part.
    let row = look::wrap_row(w, section);
    caption(w, row, "Bracket IFC");
    // A path, so longer than the other fields allow.
    let ifc_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Bracket IFC",
        "",
        1024,
    );
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Migrate bracket", move |w| {
            migrate_bracket(w, &v, &e, name_field, ifc_field)
        });
    }

    // The section picture and the accepted solid: Dimensioned solid's surface.
    let picture = w.image_from_bytes(png(&section_pixels(None)));
    let image = w.image(
        section,
        LayoutStyle::default().fixed(SECTION[0] as f32, SECTION[1] as f32),
        Visual::NONE,
        picture,
        ImageFit::Fill,
    );
    w.semantics(
        image,
        Semantics {
            role: Role::Image,
            name: Some("Part section".into()),
            ..Default::default()
        },
    );
    {
        let (v, e) = (view.clone(), editor.clone());
        w.effect(move |w| {
            let _ = w.get(e.tick);
            let shown = v.shared(w).and_then(|shared| {
                let _ = w.get(shared.turn);
                // The candidate while an acceptable change is previewed, else the accepted part.
                let previewed = e
                    .proposal
                    .borrow()
                    .as_ref()
                    .and_then(|p| p.preview.after.as_ref().ok().cloned());
                previewed.or_else(|| {
                    current(&shared, &e).and_then(|(_, history, _)| cad::evaluate(&history).ok())
                })
            });
            w.set_image_pixels(picture, SECTION, section_pixels(shown.as_ref()));
        });
    }
    status(w, section, view, &editor, "Part", |_, editor, part| match part {
        None => "no part · type a name and press New part".to_owned(),
        Some((path, history, _)) => format!(
            "{} · {path} · {} feature(s) · {}",
            history.name.clone().unwrap_or_else(|| path.clone()),
            history.features.len(),
            match editor.plane.get() {
                Some(plane) => format!("plane {} chosen for the sketch", plane.0),
                None => "no plane chosen".to_owned(),
            }
        ),
    });
    status(w, section, view, &editor, "Part features", |_, _, part| match part {
        None => "no part".to_owned(),
        Some((_, history, _)) => features_text(&history),
    });
    status(w, section, view, &editor, "Part planes", |_, editor, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        let built = cad::evaluate(&history).ok();
        let planes: Vec<String> = history
            .features
            .iter()
            .filter(|f| f.kind == FeatureKind::Plane && !f.suppressed)
            .map(|f| {
                let z = built
                    .as_ref()
                    .and_then(|b| b.anchor_mm(&cad::Reference::new(f.id, "plane", "base")))
                    .map_or("unresolved".to_owned(), |p| format!("z = {} mm", number(p[2])));
                let chosen = if editor.plane.get() == Some(f.id) {
                    " (chosen)"
                } else {
                    ""
                };
                format!("plane {} at {z}{chosen}", f.id.0)
            })
            .collect();
        if planes.is_empty() {
            "no plane · press Add plane".to_owned()
        } else {
            planes.join(" · ")
        }
    });
    value_line(w, section, view, &editor, "Solid properties", |_, _, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        match cad::evaluate(&history) {
            Err(failures) => format!("the accepted part fails: {}", cad::describe(&failures)),
            Ok(built) if !built.has_body() => {
                "no body yet · constrain a sketch on a plane and extrude it".to_owned()
            }
            Ok(built) => solid_text(&built),
        }
    });
    value_line(w, section, view, &editor, "Part volume", |_, _, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        match cad::evaluate(&history) {
            Ok(built) if built.has_body() => {
                format!("{} mm³ accepted", number(built.solid.volume_mm3))
            }
            Ok(_) => "no body yet".to_owned(),
            Err(_) => "no solid: the accepted part fails".to_owned(),
        }
    });
    value_line(w, section, view, &editor, "Bracket reference", |_, _, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        bracket_reference(&history)
    });
    status(w, section, view, &editor, "Part mounts", |_, _, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        match cad::evaluate(&history) {
            Ok(built) => {
                let mounts = part_edit::mounts(&history, &built);
                if mounts.is_empty() {
                    "no mounts · cut a hole or hold a face".to_owned()
                } else {
                    mounts
                        .iter()
                        .map(|m| m.to_string())
                        .collect::<Vec<_>>()
                        .join(" | ")
                }
            }
            Err(_) => "no mounts: the accepted part fails".to_owned(),
        }
    });

    // Planes and the sketch.
    let row = look::wrap_row(w, section);
    caption(w, row, "Plane offset");
    let offset_field = field(w, row, "Plane offset", "0 mm", 80.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Add plane", move |w| {
            let offset = look::field_text(w, offset_field);
            propose(w, &v, &e, move |_| {
                Ok(Change::Plane {
                    offset: length(&offset)?,
                })
            });
        });
    }
    caption(w, row, "Sketch plane");
    let plane_field = field(w, row, "Sketch plane", "1", 50.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Choose plane", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some((_, history, _)) = current(&shared, &e) else {
                return v.say(w, "Press New part first: there is no part to edit.");
            };
            let typed = look::field_text(w, plane_field);
            let Some(id) = feature_number(&typed) else {
                return v.say(w, format!("Sketch plane {typed:?} is not a feature number."));
            };
            match history.feature(id) {
                // A named datum plane takes a drawing like the base and its offsets (04, "named
                // datums"); `Constrain sketch` stays on the offset planes and says so.
                Some(f) if f.kind == FeatureKind::DatumPlane && !f.suppressed => {
                    e.plane.set(Some(id));
                    e.bump(w);
                    v.say(
                        w,
                        format!(
                            "Datum plane {} chosen: the next drawing goes on it.",
                            history.label(id)
                        ),
                    );
                }
                Some(f) if f.kind == FeatureKind::Plane && !f.suppressed => {
                    e.plane.set(Some(id));
                    e.bump(w);
                    let z = cad::evaluate(&history)
                        .ok()
                        .and_then(|b| b.anchor_mm(&cad::Reference::new(id, "plane", "base")))
                        .map_or("an unresolved height".to_owned(), |p| {
                            format!("z = {} mm", number(p[2]))
                        });
                    v.say(w, format!("Plane {} chosen at {z}: the next sketch goes on it.", id.0));
                }
                Some(f) => v.say(
                    w,
                    format!("{id} is a {}, not a plane: choose a plane.", f.kind.word()),
                ),
                None => v.say(w, format!("The part has no {id}.")),
            }
        });
    }
    let row = look::wrap_row(w, section);
    caption(w, row, "Sketch width");
    let width_field = field(w, row, "Sketch width", "80 mm", 80.);
    caption(w, row, "Sketch depth");
    let depth_field = field(w, row, "Sketch depth", "40 mm", 80.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Constrain sketch", move |w| {
            let (width, depth) = (
                look::field_text(w, width_field),
                look::field_text(w, depth_field),
            );
            let chosen = e.plane.get();
            propose(w, &v, &e, move |history| {
                let plane = match chosen {
                    Some(plane) => plane,
                    None => {
                        let planes: Vec<FeatureId> = history
                            .features
                            .iter()
                            .filter(|f| f.kind == FeatureKind::Plane && !f.suppressed)
                            .map(|f| f.id)
                            .collect();
                        match planes.as_slice() {
                            [only] => *only,
                            [] => return Err("the part has no plane: press Add plane".into()),
                            _ => {
                                return Err(
                                    "the part has several planes: press Choose plane first".into()
                                );
                            }
                        }
                    }
                };
                Ok(Change::Sketch {
                    plane,
                    width: length(&width)?,
                    depth: length(&depth)?,
                })
            });
        });
    }

    // The body, its hole and its mount in the assembly.
    let row = look::wrap_row(w, section);
    caption(w, row, "Extrusion height");
    let height_field = field(w, row, "Extrusion height", "8 mm", 80.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Extrude", move |w| {
            let height = look::field_text(w, height_field);
            propose(w, &v, &e, move |_| {
                Ok(Change::Extrude {
                    height: length(&height)?,
                })
            });
        });
    }
    let row = look::wrap_row(w, section);
    caption(w, row, "Hole face");
    let face_field = field(w, row, "Hole face", "top", 60.);
    caption(w, row, "Hole diameter");
    let diameter_field = field(w, row, "Hole diameter", "10 mm", 70.);
    caption(w, row, "Hole x");
    let x_field = field(w, row, "Hole x", "0 mm", 60.);
    caption(w, row, "Hole y");
    let y_field = field(w, row, "Hole y", "0 mm", 60.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Cut hole", move |w| {
            let (face, diameter, x, y) = (
                look::field_text(w, face_field),
                look::field_text(w, diameter_field),
                look::field_text(w, x_field),
                look::field_text(w, y_field),
            );
            propose(w, &v, &e, move |_| {
                Ok(Change::Hole {
                    face,
                    diameter: length(&diameter)?,
                    x: length(&x)?,
                    y: length(&y)?,
                })
            });
        });
    }
    let row = look::wrap_row(w, section);
    caption(w, row, "Held face");
    let held_field = field(w, row, "Held face", "left", 60.);
    caption(w, row, "Held at");
    let at_field = field(w, row, "Held at", "0, 0, 0 mm", 110.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Hold face", move |w| {
            let (face, at) = (look::field_text(w, held_field), look::field_text(w, at_field));
            propose(w, &v, &e, move |_| {
                Ok(Change::Hold {
                    face,
                    at_mm: coordinates(&at)?,
                })
            });
        });
    }

    // Edit a dimension in the feature list.
    let row = look::wrap_row(w, section);
    caption(w, row, "Feature");
    let feature_field = field(w, row, "Feature", "", 50.);
    caption(w, row, "Dimension");
    let dimension_field = field(w, row, "Dimension", "width_mm", 110.);
    caption(w, row, "Dimension value");
    let value_field = field(w, row, "Dimension value", "", 90.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Edit dimension", move |w| {
            let (feature, name, value) = (
                look::field_text(w, feature_field),
                look::field_text(w, dimension_field),
                look::field_text(w, value_field),
            );
            propose(w, &v, &e, move |history| {
                // No feature number: the name is a named dimension of the part, in millimetres or,
                // for a drawing's angles, in degrees.
                if feature.is_empty() {
                    return Ok(Change::Dimension {
                        value: dimension(&value)?,
                        name,
                    });
                }
                let id = feature_number(&feature)
                    .ok_or_else(|| format!("Feature {feature:?} is not a feature number"))?;
                let kind = history
                    .feature(id)
                    .ok_or_else(|| format!("the part has no {id}"))?
                    .kind;
                let (canonical, unit) = kind.parameter(&name).ok_or_else(|| {
                    format!(
                        "a {} has no dimension {name}; it takes {}",
                        kind.word(),
                        kind.parameters()
                            .iter()
                            .map(|(n, _)| *n)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
                Ok(Change::Parameter {
                    feature: id,
                    name: canonical.to_owned(),
                    value: Parameter::typed(&value, unit).map_err(|e| e.to_string())?,
                })
            });
        });
    }

    // A chamfer on a vertical edge, and removing a referenced edge or face with a repair.
    let row = look::wrap_row(w, section);
    caption(w, row, "Chamfer edge");
    let chamfer_field = field(w, row, "Chamfer edge", "left-front", 90.);
    caption(w, row, "Chamfer distance");
    let distance_field = field(w, row, "Chamfer distance", "2 mm", 70.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Add chamfer", move |w| {
            let (edge, distance) = (
                look::field_text(w, chamfer_field),
                look::field_text(w, distance_field),
            );
            propose(w, &v, &e, move |_| {
                Ok(Change::Chamfer {
                    edge,
                    distance: length(&distance)?,
                })
            });
        });
    }
    let row = look::wrap_row(w, section);
    caption(w, row, "Removed reference");
    let removed_field = field(w, row, "Removed reference", "", 140.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Remove reference", move |w| {
            let text = look::field_text(w, removed_field);
            propose(w, &v, &e, move |_| {
                Ok(Change::Remove {
                    reference: parse_reference(&text).map_err(|e| e.to_string())?,
                    repairs: Vec::new(),
                })
            });
        });
    }
    caption(w, row, "Repair choice");
    let repair_field = field(w, row, "Repair choice", "", 220.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Choose repair", move |w| {
            let typed = look::field_text(w, repair_field);
            let pending = e.proposal.borrow().clone();
            let change = match pending.as_ref().map(|p| (&p.preview.change, &p.preview.repairs)) {
                Some((Change::Draw { drawing, op, suppress }, _)) => {
                    let offered = pending
                        .as_ref()
                        .map(|p| p.preview.sketch_repairs.clone())
                        .unwrap_or_default();
                    match chosen_sketch_repair(&typed, &offered) {
                        Ok(k) => {
                            let mut suppress = suppress.clone();
                            suppress.push(k);
                            Change::Draw {
                                drawing: *drawing,
                                op: op.clone(),
                                suppress,
                            }
                        }
                        Err(why) => {
                            return v.say(w, format!("Refused: {why}. The part is unchanged."));
                        }
                    }
                }
                Some((Change::Remove { reference, repairs }, offered)) => {
                    match chosen_repair(&typed, offered) {
                        Ok(choice) => {
                            let mut repairs = repairs.clone();
                            repairs.push(choice);
                            Change::Remove {
                                reference: reference.clone(),
                                repairs,
                            }
                        }
                        Err(why) => {
                            return v.say(w, format!("Refused: {why}. The part is unchanged."));
                        }
                    }
                }
                _ => {
                    return v.say(
                        w,
                        "There is no removal or drawing conflict waiting for a repair: press \
                         Remove reference or Draw first.",
                    );
                }
            };
            propose(w, &v, &e, move |_| Ok(change));
        });
    }
    status(w, section, view, &editor, "Repair choices", |_, editor, _| {
        match editor.proposal.borrow().as_ref() {
            Some(p) if !p.preview.repairs.is_empty() => p
                .preview
                .repairs
                .iter()
                .enumerate()
                .map(|(i, c)| format!("{} · {}", i + 1, repair_text(c)))
                .collect::<Vec<_>>()
                .join(" | "),
            Some(p) if !p.preview.sketch_repairs.is_empty() => p
                .preview
                .sketch_repairs
                .iter()
                .enumerate()
                .map(|(i, k)| format!("{} · suppress k{}", i + 1, k + 1))
                .collect::<Vec<_>>()
                .join(" | "),
            _ => "no repair needed".to_owned(),
        }
    });

    // Drawing on a plane: lines, arcs and circles, trimmed and constrained.
    let row = look::wrap_row(w, section);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Start drawing", move |w| {
            let chosen = e.plane.get();
            propose(w, &v, &e, move |history| {
                let plane = match chosen {
                    Some(plane) => plane,
                    None => {
                        let planes: Vec<FeatureId> = history
                            .features
                            .iter()
                            .filter(|f| f.kind == FeatureKind::Plane && !f.suppressed)
                            .map(|f| f.id)
                            .collect();
                        match planes.as_slice() {
                            [only] => *only,
                            [] => return Err("the part has no plane: press Add plane".into()),
                            _ => {
                                return Err(
                                    "the part has several planes: press Choose plane first".into()
                                );
                            }
                        }
                    }
                };
                Ok(Change::Drawing { plane })
            });
        });
    }
    caption(w, row, "Drawing command");
    let command_field = field(w, row, "Drawing command", "", 240.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Draw", move |w| {
            let typed = look::field_text(w, command_field);
            propose(w, &v, &e, move |history| {
                let drawing = open_drawing(history)
                    .ok_or("the part has no drawing: press Start drawing")?;
                Ok(Change::Draw {
                    drawing,
                    op: sketch::parse_op(&typed).map_err(|e| e.to_string())?,
                    suppress: Vec::new(),
                })
            });
        });
    }
    let drawing_picture = w.image_from_bytes(png_sized(&drawing_pixels(None), DRAWING));
    let drawing_image = w.image(
        section,
        LayoutStyle::default().fixed(DRAWING[0] as f32, DRAWING[1] as f32),
        Visual::NONE,
        drawing_picture,
        ImageFit::Fill,
    );
    w.semantics(
        drawing_image,
        Semantics {
            role: Role::Image,
            name: Some("Part drawing".into()),
            ..Default::default()
        },
    );
    {
        let (v, e) = (view.clone(), editor.clone());
        w.effect(move |w| {
            let _ = w.get(e.tick);
            let shown = v.shared(w).and_then(|shared| {
                let _ = w.get(shared.turn);
                let (_, history, _) = current(&shared, &e)?;
                let previewed = e.proposal.borrow().as_ref().map(|p| p.preview.candidate.clone());
                shown_drawing(&history, previewed.as_ref())
            });
            let pixels = match &shown {
                Some((d, Ok(a))) => drawing_pixels(Some((d, a))),
                _ => drawing_pixels(None),
            };
            w.set_image_pixels(drawing_picture, DRAWING, pixels.into());
        });
    }
    value_line(w, section, view, &editor, "Drawing freedoms", |_, editor, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        let previewed = editor
            .proposal
            .borrow()
            .as_ref()
            .map(|p| p.preview.candidate.clone());
        match shown_drawing(&history, previewed.as_ref()) {
            None => "no drawing · press Start drawing".to_owned(),
            Some((_, Err(why))) => format!("the drawing cannot be solved: {why}"),
            Some((d, Ok(a))) => a.freedoms_text(&d),
        }
    });
    value_line(w, section, view, &editor, "Drawing geometry", |_, editor, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        let previewed = editor
            .proposal
            .borrow()
            .as_ref()
            .map(|p| p.preview.candidate.clone());
        match shown_drawing(&history, previewed.as_ref()) {
            None => "no drawing".to_owned(),
            Some((_, Err(why))) => format!("the drawing cannot be solved: {why}"),
            Some((d, Ok(a))) => d.geometry_text(&a),
        }
    });
    value_line(w, section, view, &editor, "Drawing constraints", |_, editor, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        let previewed = editor
            .proposal
            .borrow()
            .as_ref()
            .map(|p| p.preview.candidate.clone());
        match shown_drawing(&history, previewed.as_ref()) {
            None => "no drawing".to_owned(),
            Some((d, _)) => d.constraints_text(),
        }
    });
    value_line(w, section, view, &editor, "Drawing conflict", |_, editor, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        let previewed = editor
            .proposal
            .borrow()
            .as_ref()
            .map(|p| p.preview.candidate.clone());
        match shown_drawing(&history, previewed.as_ref()) {
            None => "no drawing".to_owned(),
            Some((_, Err(why))) => why,
            Some((_, Ok(a))) => match a.conflict {
                None => "no conflict".to_owned(),
                Some(c) => c.to_string(),
            },
        }
    });

    // The preview, and accepting or discarding it.
    status(w, section, view, &editor, "Part preview", |_, editor, _| {
        match editor.proposal.borrow().as_ref() {
            None => "no change previewed".to_owned(),
            Some(p) => p.preview.to_string(),
        }
    });
    value_line(w, section, view, &editor, "Preview volume", |_, editor, _| {
        match editor.proposal.borrow().as_ref() {
            None => "no change previewed".to_owned(),
            Some(p) => match (&p.preview.after, p.preview.volume_after_mm3()) {
                (Err(_), _) => "no solid: the previewed change fails".to_owned(),
                (Ok(_), Some(volume)) => format!("{} mm³ if accepted", number(volume)),
                (Ok(b), None) if b.has_body() => {
                    "no closed form for this part: press Evaluate solids after accepting".to_owned()
                }
                (Ok(_), None) => "no body yet".to_owned(),
            },
        }
    });
    status(w, section, view, &editor, "Dependent mounts", |_, editor, _| {
        match editor.proposal.borrow().as_ref() {
            None => "no change previewed".to_owned(),
            Some(p) if p.preview.mounts.is_empty() => "no mounts depend on it".to_owned(),
            Some(p) => p
                .preview
                .mounts
                .iter()
                .map(MountChange::to_string)
                .collect::<Vec<_>>()
                .join(" | "),
        }
    });
    findings(w, section, view, &editor);
    let row = look::wrap_row(w, section);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Accept change", move |w| accept(w, &v, &e));
    }
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Discard change", move |w| {
            let dropped = e.proposal.borrow_mut().take();
            e.bump(w);
            match dropped {
                Some(p) => v.say(
                    w,
                    format!("Discarded: {}. The part is unchanged.", p.preview.change),
                ),
                None => v.say(w, "There is no previewed change to discard."),
            }
        });
    }

    // Kernels qualified on this part.
    let row = look::wrap_row(w, section);
    caption(w, row, "Part STEP");
    // A path, so longer than the other fields allow.
    let step_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Part STEP",
        "",
        1024,
    );
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Compare kernels", move |w| {
            compare_kernels(w, &v, &e, step_field)
        });
    }
    {
        let e = editor.clone();
        look::button(w, row, "Cancel kernel comparison", move |w| {
            let running = e.comparing.borrow().clone();
            match running {
                Some(cancel) => {
                    cancel.cancel();
                    w.set(e.kernels, Arc::from("cancelling the kernel comparison…"));
                }
                None => w.set(e.kernels, Arc::from("no kernel comparison is running")),
            }
        });
    }
    {
        let e = editor.clone();
        look::status(w, section, "Kernel comparison", move |w| w.get(e.kernels));
    }

    // Solids beyond the plate: datums, drawings extruded and revolved, Booleans, holes, rounds,
    // shells, patterns, sections and sheet metal, evaluated by the released kernel.
    solids::controls(w, section, view, &editor);

    // Exchange: STEP AP242 in and out, the 3MF build and the solid record 05 and 07 read.
    exchange::controls(w, section, view, &editor);

    // Materials (06): a material started from evidence, a revision assigned to the open part and
    // a substitute's effect shown before it is taken.
    materials::controls(w, section, view, &editor);
    loads::controls(w, body, view, &editor);
}

/// `Compare kernels`: the open part's plate and closed form, the STEP named in `Part STEP`, and
/// every installed kernel worker, off the Content thread. Refusals land in `Kernel comparison`.
fn compare_kernels(w: &mut World, view: &Rc<Castle>, editor: &Rc<Editor>, step_field: NodeIdx) {
    let refuse = |w: &mut World, why: String| w.set(editor.kernels, Arc::from(why));
    let Some(shared) = view.shared(w) else {
        return refuse(w, "Refused: open or start a project first.".into());
    };
    let Some((path, history, _)) = current(&shared, editor) else {
        return refuse(w, "Refused: press New part first: there is no part to compare.".into());
    };
    if editor.comparing.borrow().is_some() {
        return refuse(
            w,
            "A kernel comparison is already running: wait for it or cancel it.".into(),
        );
    }
    let (plate, analytic) = match trial_plate(&history) {
        Ok(found) => found,
        Err(why) => return refuse(w, format!("Refused for {path}: {why}.")),
    };
    let step = match read_step(&look::field_text(w, step_field)) {
        Ok(step) => step,
        Err(why) => return refuse(w, format!("Refused: {why}.")),
    };
    let cancel = match Cancel::new() {
        Ok(cancel) => Arc::new(cancel),
        Err(e) => return refuse(w, format!("Refused: no cancel handle ({e}).")),
    };
    *editor.comparing.borrow_mut() = Some(cancel.clone());
    w.set(
        editor.kernels,
        Arc::from(format!(
            "comparing kernels on {path} · {} · under the worker limits…",
            plate_text(&plate, &analytic)
        )),
    );
    let name = shape_name(&path);
    let e = editor.clone();
    crate::study_waiter::wait(
        w,
        move || {
            let shape = Shape {
                name: &name,
                step: &step,
                plate,
            };
            kernels::compare_shapes(&[shape], &cancel).map(|c| summary(&c, &plate, &analytic))
        },
        move |w, outcome: Result<String, String>| {
            e.comparing.borrow_mut().take();
            let text = match outcome {
                Ok(text) => format!("{path} · {text}"),
                Err(why) => format!("{path} · no comparison: {why}"),
            };
            w.set(e.kernels, Arc::from(text));
        },
    );
}

/// The open part as the kernel trial's plate, with its closed form: refused by name unless the
/// part is a plain plate with one central through bore.
fn trial_plate(history: &History) -> Result<(Sketch, Analytic), String> {
    let found = cad::plain_plate(history).map_err(|e| e.to_string())?;
    let plate = Sketch {
        width: found.width_mm,
        depth: found.depth_mm,
        height: found.height_mm,
        bore: found.bore_mm,
        fillet: 0.,
        shell: 0.,
        top_scale: 1.,
    };
    let analytic = kernels::analytic_of(plate)?;
    Ok((plate, analytic))
}

/// The STEP named in `Part STEP`, at most 32 MiB.
fn read_step(text: &str) -> Result<Vec<u8>, String> {
    if text.trim().is_empty() {
        return Err("name a STEP file of this part in Part STEP: every kernel reads it back".into());
    }
    let file = std::fs::File::open(crate::place_form::path(text))
        .map_err(|e| format!("{} cannot be read: {e}", text.trim()))?;
    let mut step = Vec::new();
    file.take(32 * 1024 * 1024 + 1)
        .read_to_end(&mut step)
        .map_err(|e| format!("{} cannot be read: {e}", text.trim()))?;
    if !step.starts_with(b"ISO-10303-21;") {
        return Err(format!("{} is not a STEP document", text.trim()));
    }
    Ok(step)
}

/// The comparison's shape name: the part's file name without its folder or extension.
fn shape_name(path: &str) -> String {
    path.strip_prefix(MECHANICAL)
        .and_then(|rest| rest.strip_suffix(".json"))
        .unwrap_or("part")
        .to_owned()
}

fn plate_text(plate: &Sketch, analytic: &Analytic) -> String {
    format!(
        "plate {} × {} × {} mm, Ø{} mm bore · closed form {} mm³",
        number(plate.width),
        number(plate.depth),
        number(plate.height),
        number(plate.bore),
        number(analytic.volume_mm3)
    )
}

fn verdict_text(verdict: &Verdict) -> String {
    match verdict {
        Verdict::Passed => "passed".to_owned(),
        Verdict::Failed(why) => format!("failed ({why})"),
        Verdict::Untested => "untested".to_owned(),
    }
}

/// One line for the builder: the plate and its closed form, then each driver that ran with its
/// four verdicts, the reference marked as such. Nothing here selects a kernel.
fn summary(comparison: &Comparison, plate: &Sketch, analytic: &Analytic) -> String {
    let mut parts = vec![plate_text(plate, analytic)];
    if comparison.records.is_empty() {
        parts.push(format!(
            "no kernel worker of the {} is installed beside the application: nothing is qualified",
            kernels::DRIVERS.len()
        ));
        return parts.join(" · ");
    }
    for (key, record) in &comparison.records {
        let volume = record
            .volume_mm3
            .map_or("no volume".to_owned(), |v| format!("{} mm³", number(v)));
        if key.ends_with(kernels::REFERENCE_DRIVER) {
            parts.push(format!("{key}: reference {volume}, never a candidate"));
            continue;
        }
        let Some(q) = comparison.qualifications.get(key) else {
            parts.push(format!("{key}: {volume}, not qualified"));
            continue;
        };
        parts.push(format!(
            "{key}: {volume} · topology {} · precision {} · STEP readback {} · redistribution {} · {}",
            verdict_text(&q.topology),
            verdict_text(&q.precision),
            verdict_text(&q.step_readback),
            verdict_text(&q.redistribution),
            if q.release_ready() {
                "release-ready, pending owner review"
            } else {
                "not release-ready"
            }
        ));
    }
    // The release rule over this comparison, beside the kernel Lince ships.
    parts.push(format!(
        "{} · released evaluator {}",
        kernels::select(comparison),
        kernels::RELEASED_DRIVER
    ));
    parts.join(" | ")
}

/// `New part`: a new `mechanical/<name>.json` holding the part's base plane, as one guarded edit.
fn new_part(w: &mut World, view: &Rc<Castle>, editor: &Rc<Editor>, name_field: NodeIdx) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first: a part belongs to a project.");
    };
    let name = look::field_text(w, name_field);
    if let Err(e) = cad::path(Path::new(""), &name) {
        return view.say(w, format!("New part was refused: {e}."));
    }
    let path = format!("{MECHANICAL}{name}.json");
    if shared.session.borrow().bytes_of(&path).is_some() {
        return view.say(
            w,
            format!("This project already has {path}. Press Edit part, or choose another name."),
        );
    }
    let history = match part_edit::new_part(&name) {
        Ok(history) => history,
        Err(e) => return view.say(w, format!("New part was refused: {e}.")),
    };
    let bytes = history.to_json();
    super::apply_edit(
        w,
        view,
        &shared,
        &format!("New part {name}"),
        Edit::Part {
            path: path.clone(),
            features: bytes.clone(),
        },
    );
    let landed = shared.session.borrow().bytes_of(&path) == Some(bytes.as_slice());
    if !landed {
        // apply_edit has said why, in the notice.
        return;
    }
    *editor.part.borrow_mut() = Some(path.clone());
    editor.plane.set(first_plane(&history));
    editor.proposal.borrow_mut().take();
    editor.bump(w);
    select(w, &shared, &path);
    let said = w.peek(view.notice).map(|s| s.to_string()).unwrap_or_default();
    view.say(
        w,
        format!(
            "New part {path}: its base plane (plane 1, z = 0 mm) is chosen. Constrain a sketch, \
             extrude it and cut a hole; each change is previewed before you accept it. · {said}"
        ),
    );
}

/// `Migrate bracket`: the bracket in the IFC file named in `Bracket IFC` becomes the new part
/// `mechanical/<Part name>.json`, as one guarded edit. Refused, changing nothing, when the file is
/// not a bracket, when its stated volume is not its dimensions' or when the migrated part would
/// not rebuild to the analytic bracket's volume.
fn migrate_bracket(
    w: &mut World,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    name_field: NodeIdx,
    ifc_field: NodeIdx,
) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first: a part belongs to a project.");
    };
    let name = look::field_text(w, name_field);
    if let Err(e) = cad::path(Path::new(""), &name) {
        return view.say(w, format!("Migrate bracket was refused: {e}."));
    }
    let path = format!("{MECHANICAL}{name}.json");
    if shared.session.borrow().bytes_of(&path).is_some() {
        return view.say(
            w,
            format!("This project already has {path}. Choose another Part name."),
        );
    }
    let migrated = (|| -> Result<(History, f64, f64), String> {
        let sketch = read_bracket(&look::field_text(w, ifc_field))?;
        let mut history = bracket::history::carrier(sketch)?;
        history.name = Some(name.clone());
        let built = cad::rebuild(&history).map_err(|f| cad::describe(&f))?;
        let analytic = sketch.volume_mm3()?;
        if (built.solid.volume_mm3 - analytic).abs() > VOLUME_MM3 {
            return Err(format!(
                "the migrated part holds {} mm³, not the analytic bracket's {} mm³",
                number(built.solid.volume_mm3),
                number(analytic)
            ));
        }
        Ok((history, built.solid.volume_mm3, analytic))
    })();
    let (history, volume, analytic) = match migrated {
        Ok(found) => found,
        Err(why) => return view.say(w, format!("Migrate bracket was refused: {why}.")),
    };
    let bytes = history.to_json();
    super::apply_edit(
        w,
        view,
        &shared,
        &format!("Migrate bracket {name}"),
        Edit::Part {
            path: path.clone(),
            features: bytes.clone(),
        },
    );
    if shared.session.borrow().bytes_of(&path) != Some(bytes.as_slice()) {
        // apply_edit has said why, in the notice.
        return;
    }
    *editor.part.borrow_mut() = Some(path.clone());
    editor.plane.set(first_plane(&history));
    editor.proposal.borrow_mut().take();
    editor.bump(w);
    select(w, &shared, &path);
    view.say(
        w,
        format!(
            "Migrated the bracket to {path}: {} features · {} mm³, the analytic bracket's {} mm³. \
             Edit its features here; the analytic bracket stays its reference.",
            history.features.len(),
            number(volume),
            number(analytic)
        ),
    );
}

/// The bracket in an IFC file a Dimensioned solid exported, checked against its own stated volume.
fn read_bracket(text: &str) -> Result<Sketch, String> {
    use lince_document::building::bracket::{Bracket, MAX_FILE};
    if text.trim().is_empty() {
        return Err(
            "name the bracket's IFC file in Bracket IFC (Dimensioned solid's Export accepted IFC \
             writes one)"
                .into(),
        );
    }
    let file = std::fs::File::open(crate::place_form::path(text))
        .map_err(|e| format!("{} cannot be read: {e}", text.trim()))?;
    let mut ifc = String::new();
    file.take(MAX_FILE as u64 + 1)
        .read_to_string(&mut ifc)
        .map_err(|e| format!("{} cannot be read: {e}", text.trim()))?;
    let part = Bracket::read(&ifc)?;
    let [width, depth, height, bore, fillet, shell] = part.mm;
    let sketch = Sketch {
        width,
        depth,
        height,
        bore,
        fillet,
        shell,
        top_scale: part.top_scale,
    };
    let analytic = sketch.volume_mm3()?;
    if (part.net_m3 * 1e9 - analytic).abs() > VOLUME_MM3 {
        return Err(format!(
            "the file states {} mm³, but its dimensions make {} mm³",
            number(part.net_m3 * 1e9),
            number(analytic)
        ));
    }
    Ok(sketch)
}

/// The analytic bracket a part still is, against the part's rebuilt volume, or why it has none.
fn bracket_reference(history: &History) -> String {
    let sketch = match bracket::history::bracket_of(history) {
        Ok(sketch) => sketch,
        Err(why) => return format!("no analytic reference: the part is not a bracket ({why})"),
    };
    match (sketch.volume_mm3(), cad::rebuild(history)) {
        (Ok(analytic), Ok(built)) => {
            let gap = built.solid.volume_mm3 - analytic;
            format!(
                "{} mm³ analytic bracket · part {} mm³ · {} within {} mm³",
                number(analytic),
                number(built.solid.volume_mm3),
                if gap.abs() <= VOLUME_MM3 { "agrees" } else { "DISAGREES" },
                number(VOLUME_MM3)
            )
        }
        (Err(why), _) => format!("no analytic reference: {why}"),
        (_, Err(failures)) => format!("no analytic reference: {}", cad::describe(&failures)),
    }
}

/// 04's absolute volume limit for the analytic bracket.
const VOLUME_MM3: f64 = 0.01;

/// Previews the change `make` builds from the open part and holds it for `Accept change`.
fn propose(
    w: &mut World,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    make: impl FnOnce(&History) -> Result<Change, String>,
) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let Some((path, history, base)) = current(&shared, editor) else {
        return view.say(w, "Press New part first: there is no part to edit.");
    };
    let change = match make(&history) {
        Ok(change) => change,
        Err(why) => return view.say(w, format!("Refused: {why}. The part is unchanged.")),
    };
    let previewed = part_edit::preview_with(&history, &change, &mut editor.rebuilds.borrow_mut());
    let reuse = editor.rebuilds.borrow().last();
    match previewed {
        Ok(preview) => {
            w.set(
                editor.reuse,
                Arc::from(format!("the preview {reuse}").as_str()),
            );
            let text = preview.to_string();
            *editor.proposal.borrow_mut() = Some(Proposal {
                path,
                base,
                preview,
                sources: Vec::new(),
            });
            editor.bump(w);
            view.say(w, format!("Previewed, not accepted: {text}"));
        }
        Err(e) => {
            view.say(w, format!("Refused: {e}. The part is unchanged."));
        }
    }
}

/// `Accept change`: publishes an acceptable preview as one guarded edit; refuses one that fails.
fn accept(w: &mut World, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let Some(proposal) = editor.proposal.borrow().clone() else {
        return view.say(w, "There is nothing to accept: preview a change first.");
    };
    if !proposal.preview.acceptable() {
        return view.say(
            w,
            format!(
                "Not accepted: {}. Change the dimension or discard the change.",
                proposal.preview
            ),
        );
    }
    let now = shared
        .session
        .borrow()
        .bytes_of(&proposal.path)
        .map(<[u8]>::to_vec);
    if now.as_deref() != Some(proposal.base.as_slice()) {
        editor.proposal.borrow_mut().take();
        editor.bump(w);
        return view.say(
            w,
            format!(
                "Not accepted: {} changed since this preview (another view, Undo or Redo). \
                 Preview the change again.",
                proposal.path
            ),
        );
    }
    let bytes = proposal.preview.candidate.to_json();
    let part = Edit::Part {
        path: proposal.path.clone(),
        features: bytes.clone(),
    };
    // An import publishes its file with the feature that reads it, so one Undo takes both back.
    let edit = if proposal.sources.is_empty() {
        part
    } else {
        let mut edits: Vec<Edit> = proposal
            .sources
            .iter()
            .map(|(path, bytes)| Edit::Source {
                path: path.clone(),
                bytes: bytes.clone(),
            })
            .collect();
        edits.push(part);
        Edit::Batch(edits)
    };
    super::apply_edit(
        w,
        view,
        &shared,
        &format!("Accept {}", proposal.preview.change),
        edit,
    );
    let landed = shared.session.borrow().bytes_of(&proposal.path) == Some(bytes.as_slice());
    if landed {
        editor.proposal.borrow_mut().take();
        if let Change::Plane { .. } = proposal.preview.change
            && editor.plane.get().is_none()
        {
            editor.plane.set(first_plane(&proposal.preview.candidate));
        }
        editor.bump(w);
    }
}

/// The part open in this view: the one chosen, or else the project's first feature history.
/// Returns its path, its history and its exact bytes.
fn current(shared: &Shared, editor: &Editor) -> Option<(String, History, Vec<u8>)> {
    let session = shared.session.borrow();
    let sources = session.sources();
    let chosen = editor.part.borrow().clone();
    if let Some(path) = chosen
        && let Some(staged) = sources.get(&path)
        && let Ok(history) = cad::from_json(&staged.bytes)
    {
        return Some((path, history, staged.bytes.clone()));
    }
    sources
        .iter()
        .filter(|(path, _)| path.starts_with(MECHANICAL) && path.ends_with(".json"))
        .find_map(|(path, staged)| {
            cad::from_json(&staged.bytes)
                .ok()
                .map(|history| (path.clone(), history, staged.bytes.clone()))
        })
}

/// A status line that reads the open part again whenever the project or this editor changes.
fn status(
    w: &mut World,
    parent: NodeIdx,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    name: &str,
    text: impl Fn(&mut World, &Editor, Option<(String, History, Vec<u8>)>) -> String + 'static,
) {
    let (v, e) = (view.clone(), editor.clone());
    look::status(w, parent, name, move |w| {
        let _ = w.get(e.tick);
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let part = current(&shared, &e);
        Arc::from(text(w, &e, part))
    });
}

/// A status line like [`status`], but a focusable `value` whose text a builder can copy.
fn value_line(
    w: &mut World,
    parent: NodeIdx,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    name: &str,
    text: impl Fn(&mut World, &Editor, Option<(String, History, Vec<u8>)>) -> String + 'static,
) {
    let (v, e) = (view.clone(), editor.clone());
    value(w, parent, name, move |w| {
        let _ = w.get(e.tick);
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        let part = current(&shared, &e);
        Arc::from(text(w, &e, part))
    });
}

/// One finding of the previewed change: a failed constraint or a dependent mount, in the part it
/// belongs to.
#[derive(Clone, PartialEq)]
struct Finding {
    /// The control's name: `Failed constraint` or `Dependent mount`.
    name: &'static str,
    /// The part's source.
    path: String,
    text: String,
}

/// The failed constraints and the dependent mounts of the previewed change, each its own control:
/// a row framing the part it names, or a value when no project object can be named.
fn findings(w: &mut World, section: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let host = look::column(w, section, 2.);
    let (v, e) = (view.clone(), editor.clone());
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let _ = w.get(e.tick);
            let Some(shared) = v.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            let proposal = e.proposal.borrow();
            let Some(p) = proposal.as_ref() else {
                return Vec::new();
            };
            let mut out = Vec::new();
            if let Err(failures) = &p.preview.after {
                for f in failures {
                    let dependents = if f.dependents.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " · dependents {}",
                            f.dependents
                                .iter()
                                .map(|d| d.0.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    out.push(Finding {
                        name: "Failed constraint",
                        path: p.path.clone(),
                        text: format!("feature {} · {}{dependents}", f.feature.0, f.reason),
                    });
                }
            }
            for m in &p.preview.mounts {
                out.push(Finding {
                    name: "Dependent mount",
                    path: p.path.clone(),
                    text: m.to_string(),
                });
            }
            out
        },
        move |w, parent, finding: &Finding| {
            let shared = built.shared(w);
            let object = shared.as_ref().and_then(|shared| {
                ObjectRef::new(
                    shared.project.clone(),
                    Vec::new(),
                    Discipline::Mechanical,
                    ObjectKey::Source {
                        path: finding.path.clone(),
                    },
                )
                .ok()
            });
            match object {
                Some(object) => {
                    let (v, path, text) = (built.clone(), finding.path.clone(), finding.text.clone());
                    let choose = move |w: &mut World| {
                        let Some(shared) = v.shared(w) else { return };
                        select(w, &shared, &path);
                        v.say(w, format!("Framed {path} · {text}"));
                    };
                    object_row(w, parent, finding.name, &finding.text, &object, choose)
                }
                None => {
                    let text: Arc<str> = Arc::from(finding.text.as_str());
                    value(w, parent, finding.name, move |_| text.clone())
                }
            }
        },
    );
}

/// A named one-line field.
fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        64,
    )
}

/// Selects the part's source for every view of the project.
fn select(w: &mut World, shared: &Rc<Shared>, path: &str) {
    if let Ok(object) = ObjectRef::new(
        shared.project.clone(),
        Vec::new(),
        Discipline::Mechanical,
        ObjectKey::Source {
            path: path.to_owned(),
        },
    ) {
        shared.select(w, Some(object));
    }
}

/// A length as typed into a millimetre field.
fn length(text: &str) -> Result<Parameter, String> {
    Parameter::typed(text, "mm").map_err(|e| e.to_string())
}

/// A named dimension as typed: `80 mm` (a bare number is millimetres) or `60 deg`.
fn dimension(text: &str) -> Result<Parameter, String> {
    if text.trim().ends_with("deg") {
        Parameter::typed(text, "deg").map_err(|e| e.to_string())
    } else {
        length(text)
    }
}

/// `x, y, z` in millimetres, a missing coordinate being 0: `0`, `0, 0, 0` or `10, 5, 0 mm`.
fn coordinates(text: &str) -> Result<[f64; 3], String> {
    let text = text.trim();
    let text = text.strip_suffix("mm").unwrap_or(text);
    let mut out = [0.; 3];
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() > 3 {
        return Err(format!("{text:?} has more than three coordinates"));
    }
    for (slot, part) in out.iter_mut().zip(&parts) {
        if part.is_empty() {
            continue;
        }
        *slot = part
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("{part:?} is not a coordinate in mm"))?;
    }
    Ok(out)
}

/// The repair a builder chose among `offered`: its number in `Repair choices`, or its text.
fn chosen_repair(
    typed: &str,
    offered: &[lince_world::cad::history::RepairChoice],
) -> Result<lince_world::cad::history::RepairChoice, String> {
    let typed = typed.trim();
    if offered.is_empty() {
        return Err("no repair is waiting to be chosen".into());
    }
    if let Ok(n) = typed.parse::<usize>() {
        return n
            .checked_sub(1)
            .and_then(|i| offered.get(i))
            .cloned()
            .ok_or_else(|| format!("choose a repair numbered 1 to {}, not {n}", offered.len()));
    }
    offered
        .iter()
        .find(|c| repair_text(c) == typed)
        .cloned()
        .ok_or_else(|| format!("{typed:?} is not one of the repair choices listed"))
}

/// A drawing repair as typed: its number in `Repair choices`, or `suppress k3`.
fn chosen_sketch_repair(typed: &str, offered: &[usize]) -> Result<usize, String> {
    let typed = typed.trim();
    if offered.is_empty() {
        return Err("no repair is waiting to be chosen".into());
    }
    if let Ok(n) = typed.parse::<usize>() {
        return n
            .checked_sub(1)
            .and_then(|i| offered.get(i))
            .copied()
            .ok_or_else(|| format!("choose a repair numbered 1 to {}, not {n}", offered.len()));
    }
    offered
        .iter()
        .copied()
        .find(|k| format!("suppress k{}", k + 1) == typed)
        .ok_or_else(|| format!("{typed:?} is not one of the repair choices listed"))
}

/// The open drawing: the part's last live drawing feature.
fn open_drawing(history: &History) -> Option<FeatureId> {
    history
        .features
        .iter()
        .rev()
        .find(|f| f.kind == FeatureKind::Drawing && !f.suppressed)
        .map(|f| f.id)
}

/// The drawing to show: the previewed one while a change is previewed, else the accepted one,
/// solved, with what it says.
fn shown_drawing(
    history: &History,
    previewed: Option<&History>,
) -> Option<(sketch::Drawing, Result<sketch::Analysis, String>)> {
    let source = previewed.unwrap_or(history);
    let id = open_drawing(source)?;
    let d = source.drawings.get(&id).cloned().unwrap_or_default();
    let analysis = sketch::analyse(&d, &|p: &Parameter, unit: &str| {
        part_edit::drawing_value(source, p, unit)
    });
    Some((d, analysis))
}

/// The drawing as a picture: every curve and point that can still move in amber, the fixed ones
/// in teal, fitted to the picture.
fn drawing_pixels(shown: Option<(&sketch::Drawing, &sketch::Analysis)>) -> Vec<u8> {
    let [wd, ht] = DRAWING;
    let mut px = vec![0u8; (wd * ht * 4) as usize];
    for pixel in px.chunks_mut(4) {
        pixel.copy_from_slice(&[32, 36, 40, 255]);
    }
    let Some((d, a)) = shown else {
        return px;
    };
    const FREE: [u8; 4] = [240, 176, 64, 255];
    const FIXED: [u8; 4] = [90, 173, 189, 255];
    let curves: Vec<(Vec<[f64; 2]>, bool)> = (0..d.curves.len())
        .map(|i| (d.samples(i, &a.points, &a.radii), a.free_curve(d, i)))
        .collect();
    let used: Vec<usize> = (0..d.curves.len()).flat_map(|i| d.curve_points(i)).collect();
    let all: Vec<[f64; 2]> = curves
        .iter()
        .flat_map(|(s, _)| s.iter().copied())
        .chain(used.iter().map(|p| a.points[*p]))
        .collect();
    if all.is_empty() {
        return px;
    }
    let lo = all.iter().fold([f64::MAX; 2], |m, q| [m[0].min(q[0]), m[1].min(q[1])]);
    let hi = all.iter().fold([f64::MIN; 2], |m, q| [m[0].max(q[0]), m[1].max(q[1])]);
    let scale = ((wd as f64 - 16.) / (hi[0] - lo[0]).max(1e-9))
        .min((ht as f64 - 16.) / (hi[1] - lo[1]).max(1e-9))
        .min(1e6);
    let to = |q: [f64; 2]| {
        [
            8. + (q[0] - lo[0]) * scale,
            ht as f64 - 8. - (q[1] - lo[1]) * scale,
        ]
    };
    let mut put = |x: f64, y: f64, colour: [u8; 4]| {
        if x >= 0. && y >= 0. && (x as u32) < wd && (y as u32) < ht {
            let at = 4 * (y as usize * wd as usize + x as usize);
            px[at..at + 4].copy_from_slice(&colour);
        }
    };
    for (samples, free) in &curves {
        let colour = if *free { FREE } else { FIXED };
        for pair in samples.windows(2) {
            let (a0, b0) = (to(pair[0]), to(pair[1]));
            let steps = (b0[0] - a0[0]).abs().max((b0[1] - a0[1]).abs()).ceil().max(1.) as usize;
            for n in 0..=steps.min(4096) {
                let t = n as f64 / steps as f64;
                put(a0[0] + (b0[0] - a0[0]) * t, a0[1] + (b0[1] - a0[1]) * t, colour);
            }
        }
    }
    for p in used {
        let colour = if a.free_points.contains(&p) { FREE } else { FIXED };
        let c = to(a.points[p]);
        for dx in -2..=2 {
            for dy in -2..=2 {
                put(c[0] + dx as f64, c[1] + dy as f64, colour);
            }
        }
    }
    px
}

/// A feature number as typed: `4` or `feature 4`.
fn feature_number(text: &str) -> Option<FeatureId> {
    let digits = text.trim().trim_start_matches("feature").trim();
    digits.parse::<u32>().ok().map(FeatureId)
}

/// The part's first live datum plane.
fn first_plane(history: &History) -> Option<FeatureId> {
    history
        .features
        .iter()
        .find(|f| f.kind == FeatureKind::Plane && !f.suppressed)
        .map(|f| f.id)
}

/// The feature list as a builder reads it: each feature's number, kind, what it stands on and
/// every parameter with its unit, then the named dimensions.
fn features_text(history: &History) -> String {
    if history.features.is_empty() {
        return "no features · press Add plane".to_owned();
    }
    let mut lines: Vec<String> = history
        .features
        .iter()
        .map(|f| {
            let on = f
                .inputs
                .iter()
                .map(|r| match r.role {
                    "plane" => format!(" on plane {}", r.feature.0),
                    _ => format!(" on {} of {}", r.tag, r.feature.0),
                })
                .collect::<String>();
            let parameters = f
                .kind
                .parameters()
                .iter()
                .filter_map(|(name, _)| {
                    f.parameters.get(*name).map(|p| match p.drives() {
                        Some(dimension) => format!("{name} = {dimension}"),
                        None => format!("{name} {} {}", p.text, p.unit),
                    })
                })
                .collect::<Vec<_>>();
            let suppressed = if f.suppressed { " · suppressed" } else { "" };
            let named = history
                .names
                .get(&f.id)
                .map_or(String::new(), |n| format!(" {n}"));
            if parameters.is_empty() {
                format!("{} {}{named}{on}{suppressed}", f.id.0, f.kind.word())
            } else {
                format!(
                    "{} {}{named}{on} · {}{suppressed}",
                    f.id.0,
                    f.kind.word(),
                    parameters.join(" · ")
                )
            }
        })
        .collect();
    if !history.removed.is_empty() {
        lines.push(format!(
            "removed: {}",
            history
                .removed
                .iter()
                .map(|r| r.to_string())
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    if !history.parameters.is_empty() {
        lines.push(format!(
            "dimensions: {}",
            history
                .parameters
                .iter()
                .map(|(name, p)| format!("{name} {} {}", p.text, p.unit))
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    lines.join(" | ")
}

/// The accepted solid, as Dimensioned solid's `Solid properties` line reads it.
fn solid_text(built: &Built) -> String {
    let [x, y, z] = built.solid.extent_mm;
    let holes = built
        .solid
        .holes
        .iter()
        .map(|h| {
            format!(
                "Ø{} mm at ({}, {}) mm",
                number(h.diameter_mm),
                number(h.centre_mm[0]),
                number(h.centre_mm[1])
            )
        })
        .collect::<Vec<_>>();
    format!(
        "exact {} mm³ · x {} to {} mm · y {} to {} mm · z {} to {} mm · {}",
        number(built.solid.volume_mm3),
        number(x[0]),
        number(x[1]),
        number(y[0]),
        number(y[1]),
        number(z[0]),
        number(z[1]),
        if holes.is_empty() {
            "no holes".to_owned()
        } else {
            format!("holes {}", holes.join(", "))
        }
    )
}

/// The XZ section through the part's first hole (or its middle), Dimensioned solid's picture:
/// material in teal, holes and empty space dark.
fn section_pixels(built: Option<&Built>) -> Arc<[u8]> {
    let [width, height] = [SECTION[0] as usize, SECTION[1] as usize];
    let mut pixels = vec![0u8; width * height * 4];
    let body = built.filter(|b| b.has_body());
    for y in 0..height {
        for x in 0..width {
            let mut colour = [32, 36, 40, 255];
            if let Some(b) = body {
                let [ex, ey, ez] = b.solid.extent_mm;
                let (sx, sz) = (ex[1] - ex[0], ez[1] - ez[0]);
                let scale = (232. / sx).min(82. / sz);
                let cx = (ex[0] + ex[1]) / 2.;
                // The cut runs through the first hole's axis, so the bore shows.
                let ys = b
                    .solid
                    .holes
                    .first()
                    .map_or((ey[0] + ey[1]) / 2., |h| h.centre_mm[1]);
                let px = cx + (x as f64 - 127.5) / scale;
                let pz = ez[0] + (89.5 - y as f64) / scale;
                let inside = px >= ex[0] && px <= ex[1] && pz >= ez[0] && pz <= ez[1];
                let drilled = b.solid.holes.iter().any(|h| {
                    let r = h.diameter_mm / 2.;
                    let dy = ys - h.centre_mm[1];
                    dy.abs() < r
                        && (px - h.centre_mm[0]).abs() < (r * r - dy * dy).sqrt()
                        && pz >= ez[1] - h.depth_mm
                });
                if inside && !drilled {
                    colour = [90, 173, 189, 255];
                }
            }
            let start = 4 * (width * y + x);
            pixels[start..start + 4].copy_from_slice(&colour);
        }
    }
    pixels.into()
}

/// The section picture encoded as PNG, the first time it is shown, so its natural size is the
/// size every later frame is drawn at.
fn png(pixels: &[u8]) -> Arc<[u8]> {
    png_sized(pixels, SECTION)
}

pub(super) fn png_sized(pixels: &[u8], size: [u32; 2]) -> Arc<[u8]> {
    let encoded = image::RgbaImage::from_raw(size[0], size[1], pixels.to_vec()).and_then(
        |img| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut out, image::ImageFormat::Png)
                .ok()?;
            Some(out.into_inner())
        },
    );
    Arc::from(encoded.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part_edit(path: &str, history: &History) -> Edit {
        Edit::Part {
            path: path.to_owned(),
            features: history.to_json(),
        }
    }

    /// A bracket exported as IFC migrates to a part whose volume is the analytic bracket's; a file
    /// whose stated volume is not its dimensions' is refused; an edit that leaves the bracket family
    /// drops the reference by name.
    #[test]
    fn an_exported_bracket_migrates_with_its_analytic_reference() {
        use lince_document::building::bracket::Bracket;
        let sketch = Sketch {
            width: 80.,
            depth: 40.,
            height: 8.,
            bore: 10.,
            fillet: 4.,
            shell: 2.,
            top_scale: 1.1,
        };
        let solid = bracket::Solid::build(sketch).expect("the analytic bracket");
        let mut exported = Bracket {
            id: 7,
            designation: "Bracket".into(),
            revision: "1".into(),
            material: "Steel".into(),
            mm: [80., 40., 8., 10., 4., 2.],
            top_scale: 1.1,
            net_m3: solid.exact_mm3 / 1e9,
            xyz_mm: solid.xyz.clone(),
            triangles: solid.triangles.clone(),
        };
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("bracket.ifc");
        std::fs::write(&file, exported.write("2026-01-01T00:00:00Z").expect("IFC")).unwrap();
        let read = read_bracket(file.to_str().unwrap()).expect("the bracket");
        assert!(read == sketch);
        let history = bracket::history::carrier(read).expect("the part");
        // By hand: (3186.2655 − 25π) × ∫₀⁸ f² − (2732.5664 − 25π) × ∫₂⁸ f², f = 1 + z/80.
        let line = bracket_reference(&history);
        assert!(line.starts_with("9446.5111 mm³ analytic bracket"), "{line}");
        assert!(line.contains("agrees"), "{line}");
        exported.net_m3 *= 1.01;
        std::fs::write(&file, exported.write("2026-01-01T00:00:00Z").expect("IFC")).unwrap();
        assert!(read_bracket(file.to_str().unwrap()).is_err());
        assert!(read_bracket("").is_err());
        let plain = bracket::history::carrier(Sketch {
            fillet: 0.,
            shell: 0.,
            top_scale: 1.,
            ..sketch
        })
        .expect("the plain part");
        assert!(bracket_reference(&plain).starts_with("24971.6815 mm³ analytic bracket"));
        let edited = part_edit::propose(
            &plain,
            &Change::Hole {
                face: "top".into(),
                diameter: length("4").expect("mm"),
                x: length("25").expect("mm"),
                y: length("0").expect("mm"),
            },
        )
        .expect("a second hole");
        assert!(bracket_reference(&edited).starts_with("no analytic reference"));
    }

    /// The Mechanical writer stages an acceptable part, refuses one whose features fail, and never
    /// overwrites a `mechanical/` file that is not a feature history.
    #[test]
    fn the_part_writer_refuses_what_the_preview_refuses() {
        let mut part = part_edit::new_part("carrier").expect("a new part");
        let plane = part.features[0].id;
        for change in [
            Change::Sketch {
                plane,
                width: length("80").expect("mm"),
                depth: length("40").expect("mm"),
            },
            Change::Extrude {
                height: length("8").expect("mm"),
            },
            Change::Hole {
                face: "top".into(),
                diameter: length("10").expect("mm"),
                x: length("0").expect("mm"),
                y: length("0").expect("mm"),
            },
        ] {
            part = part_edit::propose(&part, &change).expect("a change the part takes");
        }
        let staged = BTreeMap::new();
        let written = writer(&part_edit("mechanical/carrier.json", &part), &staged)
            .expect("an acceptable part is written");
        assert_eq!(written["mechanical/carrier.json"], part.to_json());

        // 8 mm cannot hold the 10 mm bore: what the preview refuses, the writer refuses too.
        let sketch = part.features[1].id;
        let narrow = part_edit::propose(
            &part,
            &Change::Parameter {
                feature: sketch,
                name: "width_mm".into(),
                value: length("8").expect("mm"),
            },
        )
        .expect("the change itself is well formed");
        assert!(matches!(
            writer(&part_edit("mechanical/carrier.json", &narrow), &staged),
            Err(Error::Refused(why)) if why.contains("leaves the body")
        ));

        // A new part's name can never leave `mechanical/`, and a path outside it is no part.
        assert!(writer(&part_edit("mechanical/../carrier.json", &part), &staged).is_err());
        assert!(writer(&part_edit("assembly/carrier.json", &part), &staged).is_err());

        // An opening under `mechanical/` is not a feature history: it stays exactly as it is.
        let opening = BTreeMap::from([(
            "mechanical/opening.json".to_owned(),
            Staged::new(
                br#"{"occurrence":"head-test","frame":"board-top","port":"sense","opening_centre_x_mm":10,"opening_width_mm":6,"plug_width_mm":5}"#.to_vec(),
                lince_ailuros_package::Role::Source,
            ),
        )]);
        assert!(matches!(
            writer(&part_edit("mechanical/opening.json", &part), &opening),
            Err(Error::Unsupported { .. })
        ));

        // The blank part a project seeds is opened and rewritten in the same schema.
        let seeded = BTreeMap::from([(
            "mechanical/head.json".to_owned(),
            Staged::new(
                br#"{"schema":"ailuros.features/1","name":"head","features":[]}"#.to_vec(),
                lince_ailuros_package::Role::Source,
            ),
        )]);
        let based = part_edit::new_part("head").expect("a base plane");
        let rewritten = writer(&part_edit("mechanical/head.json", &based), &seeded)
            .expect("the seeded part is rewritten");
        assert_eq!(
            cad::from_json(&rewritten["mechanical/head.json"]).expect("read back"),
            based
        );
    }

    /// A repair is chosen by its number in `Repair choices` or by its text, never outside them.
    #[test]
    fn a_repair_is_chosen_among_those_offered() {
        use lince_world::cad::history::{Reference, RepairChoice};
        let suppress = RepairChoice::Suppress {
            feature: FeatureId(5),
        };
        let retarget = RepairChoice::Retarget {
            feature: FeatureId(5),
            from: Reference::new(FeatureId(3), "edge", "left-front"),
            to: Reference::new(FeatureId(3), "edge", "right-front"),
        };
        let offered = vec![retarget.clone(), suppress.clone()];
        assert_eq!(chosen_repair("2", &offered), Ok(suppress.clone()));
        assert_eq!(chosen_repair(" suppress feature 5 ", &offered), Ok(suppress));
        assert_eq!(
            chosen_repair("retarget feature 5 to 3/edge:right-front", &offered),
            Ok(retarget)
        );
        assert!(chosen_repair("3", &offered).is_err());
        assert!(chosen_repair("0", &offered).is_err());
        assert!(chosen_repair("suppress feature 4", &offered).is_err());
        assert!(chosen_repair("1", &[]).is_err());
    }

    /// A drawing repair is chosen by its number or its text among those offered; the drawing
    /// picture marks what can still move in amber and what is fixed in teal; a named dimension
    /// takes millimetres or degrees.
    #[test]
    fn a_drawing_repair_is_chosen_and_its_freedoms_are_drawn() {
        assert_eq!(chosen_sketch_repair("2", &[5, 7]), Ok(7));
        assert_eq!(chosen_sketch_repair(" suppress k6 ", &[5, 7]), Ok(5));
        assert!(chosen_sketch_repair("suppress k1", &[5, 7]).is_err());
        assert!(chosen_sketch_repair("3", &[5, 7]).is_err());
        assert!(chosen_sketch_repair("1", &[]).is_err());
        assert_eq!(dimension("60 deg").unwrap().unit, "deg");
        assert_eq!(dimension("80").unwrap().unit, "mm");
        assert!(dimension("8 cm").is_err());

        // One horizontal line fixed at both ends (teal), one free line (amber).
        let mut d = sketch::Drawing::default();
        for op in [
            "line 0,0 100,0",
            "fix p1 = 0, 0",
            "fix p2 = 100, 0",
            "line 0,50 100,100",
        ] {
            d = d.apply(&sketch::parse_op(op).unwrap()).unwrap();
        }
        let a = sketch::analyse(&d, &|p: &Parameter, unit: &str| {
            part_edit::drawing_value(&History::default(), p, unit)
        })
        .unwrap();
        assert_eq!(a.freedoms, 4);
        let px = drawing_pixels(Some((&d, &a)));
        let colour = |x: usize, y: usize| {
            let at = 4 * (y * DRAWING[0] as usize + x);
            [px[at], px[at + 1], px[at + 2]]
        };
        // Fitted: x 0..100 and y 0..100 map to pixels 8..248, y up; scale 2.4 px/mm.
        assert_eq!(colour(128, 248), [90, 173, 189], "the fixed line at y = 0");
        assert_eq!(colour(128, 68), [240, 176, 64], "the free line at x = 50, y = 75");
    }

    #[test]
    fn typed_coordinates_and_feature_numbers() {
        assert_eq!(coordinates("0, 0, 0 mm"), Ok([0., 0., 0.]));
        assert_eq!(coordinates("10"), Ok([10., 0., 0.]));
        assert!(coordinates("1, 2, 3, 4").is_err());
        assert!(coordinates("x").is_err());
        assert_eq!(feature_number("feature 4"), Some(FeatureId(4)));
        assert_eq!(feature_number("2"), Some(FeatureId(2)));
        assert_eq!(feature_number("plane"), None);
    }

    /// Ailuros 04 box 2 from the Part group: the open part's own features give the kernel trial
    /// and its closed form, a part of another shape is refused by name, and the comparison runs
    /// over the named STEP with whatever kernel workers are installed (here none).
    #[test]
    fn compare_kernels_uses_the_open_part_and_refuses_other_shapes() {
        let carrier = cad::plate(100., 40., 8., 10.).expect("a plate part");
        let (plate, analytic) = trial_plate(&carrier).expect("a plain plate");
        assert_eq!(
            (plate.width, plate.depth, plate.height, plate.bore),
            (100., 40., 8., 10.)
        );
        // (4000 − 25π) × 8 mm³, from 04's formula, not from the editor.
        let expected = (4000. - 25. * std::f64::consts::PI) * 8.;
        assert!((analytic.volume_mm3 - expected).abs() < 1e-9);

        let mut bare = carrier.clone();
        for f in bare.features.iter_mut() {
            if f.kind == FeatureKind::Hole {
                f.suppressed = true;
            }
        }
        let why = trial_plate(&bare).err().expect("no bore, no closed form");
        assert!(why.contains("0 hole feature(s)"), "{why}");
        let blank = part_edit::new_part("blank").expect("a new part");
        assert!(trial_plate(&blank).is_err());

        assert!(read_step("").unwrap_err().contains("Part STEP"));
        let scratch = tempfile::tempdir().expect("a scratch folder");
        let text = scratch.path().join("not.step");
        std::fs::write(&text, b"solid ascii").expect("written");
        assert!(read_step(text.to_str().unwrap()).unwrap_err().contains("not a STEP"));
        let step_path = scratch.path().join("carrier.step");
        std::fs::write(
            &step_path,
            include_bytes!("../../../../laboratory/data/carrier-plate.step"),
        )
        .expect("written");
        let step = read_step(step_path.to_str().unwrap()).expect("the carrier plate STEP");

        let workers = tempfile::tempdir().expect("an empty worker folder");
        let cancel = Cancel::new().expect("a cancel handle");
        let comparison = kernels::compare_shapes_in(
            workers.path(),
            &[Shape {
                name: &shape_name("mechanical/carrier.json"),
                step: &step,
                plate,
            }],
            &cancel,
        )
        .expect("the comparison runs with no worker installed");
        assert!(comparison.records.is_empty());
        assert_eq!(comparison.lines.iter().filter(|l| l.contains("adapter absent")).count(), 6);
        let text = summary(&comparison, &plate, &analytic);
        assert!(
            text.starts_with("plate 100 × 40 × 8 mm, Ø10 mm bore · closed form 31371.68"),
            "{text}"
        );
        assert!(text.contains("nothing is qualified"), "{text}");
    }
}
