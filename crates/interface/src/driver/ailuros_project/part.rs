use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::rc::{Rc, Weak};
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

use super::{Castle, Shared, group, object_row, value};

pub(super) mod exchange;
pub(crate) mod materials;
mod solids;
pub(crate) mod loads;

const MECHANICAL: &str = "mechanical/";
const SECTION: [u32; 2] = [256, 96];
const DRAWING: [u32; 2] = [256, 256];

struct Editor {
    part: RefCell<Option<String>>,
    plane: Cell<Option<FeatureId>>,
    proposal: RefCell<Option<Proposal>>,
    tick: Signal<u64>,
    solids: Rc<solids::Solids>,
    kernels: Signal<Arc<str>>,
    comparison_inputs: RefCell<Option<(exchange::Snapshot, String)>>,
    comparing: RefCell<Option<Arc<Cancel>>>,
    rebuilds: RefCell<cad::Rebuilds>,
    reuse: Signal<Arc<str>>,
}

#[derive(Clone)]
struct Proposal {
    owner: Weak<Shared>,
    path: String,
    base: Vec<u8>,
    preview: Preview,
    import: Option<exchange::ImportSource>,
}

impl Proposal {
    fn current(&self, shared: &Rc<Shared>) -> bool {
        self.owner.ptr_eq(&Rc::downgrade(shared))
            && shared.session.borrow().bytes_of(&self.path) == Some(self.base.as_slice())
    }
}

#[derive(Default)]
struct PartDraft {
    part: Option<String>,
    plane: Option<FeatureId>,
    proposal: Option<Proposal>,
    reuse: Option<Arc<str>>,
}

impl Editor {
    fn follow_project(self: &Rc<Self>, w: &mut World, view: &Rc<Castle>) {
        let (v, e) = (view.clone(), self.clone());
        let mut active = Weak::<Shared>::new();
        let mut drafts = Vec::<(Weak<Shared>, PartDraft)>::new();
        w.effect(move |w| {
            let shared = v.shared(w);
            let next = shared.as_ref().map(Rc::downgrade).unwrap_or_default();
            let switched = !active.ptr_eq(&next);
            if switched {
                drafts.retain(|(owner, _)| owner.strong_count() > 0);
                let draft = drafts
                    .iter()
                    .position(|(owner, _)| owner.ptr_eq(&next))
                    .map(|i| drafts.swap_remove(i).1)
                    .unwrap_or_default();
                let previous = PartDraft {
                    part: e.part.replace(draft.part),
                    plane: e.plane.replace(draft.plane),
                    proposal: e.proposal.replace(draft.proposal),
                    reuse: w.peek(e.reuse),
                };
                if active.strong_count() > 0 {
                    drafts.push((active.clone(), previous));
                }
                active = next;
                w.set(
                    e.reuse,
                    draft
                        .reuse
                        .unwrap_or_else(|| Arc::from("no preview evaluated yet")),
                );
            }
            let stale = shared.is_some_and(|s| {
                let _ = w.get(s.turn);
                e.proposal.borrow().as_ref().is_some_and(|p| !p.current(&s))
            });
            if stale {
                e.proposal.borrow_mut().take();
            }
            if switched || stale {
                e.bump(w);
            }
        });
    }

    fn bump(&self, w: &mut World) {
        let n = w.peek(self.tick).unwrap_or(0);
        w.set(self.tick, n.wrapping_add(1));
    }
}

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
            Some(existing) => {
                cad::from_json(&existing.bytes).map_err(|e| Error::Unsupported {
                    what: path.clone(),
                    reason: format!(
                        "it is not a feature history this editor rewrites ({e}), so it stays \
                         exactly as it is"
                    ),
                })?;
            }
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

pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Part");
    let editor = Rc::new(Editor {
        part: RefCell::default(),
        plane: Cell::new(None),
        proposal: RefCell::default(),
        tick: w.signal(0u64),
        solids: solids::Solids::new(w),
        kernels: w.signal(Arc::<str>::from("no comparison run")),
        comparison_inputs: RefCell::default(),
        comparing: RefCell::default(),
        rebuilds: RefCell::new(cad::Rebuilds::new()),
        reuse: w.signal(Arc::<str>::from("no preview evaluated yet")),
    });
    editor.follow_project(w, view);

    let row = look::wrap_row(w, section);
    let name_field = labeled_field(w, row, "Part name", "carrier", 150.);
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

    let row = look::wrap_row(w, section);
    let ifc_field = text_field(w, row, "Bracket IFC", 220., 1024);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Migrate bracket", move |w| {
            migrate_bracket(w, &v, &e, name_field, ifc_field)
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
    let details = look::column(w, section, 0.);
    let (v, e) = (view.clone(), editor.clone());
    let (active, selected) = (view.clone(), editor.clone());
    look::keyed(
        w,
        details,
        move |w| {
            let _ = w.get(selected.tick);
            active
                .shared(w)
                .and_then(|shared| {
                    let _ = w.get(shared.turn);
                    current(&shared, &selected).map(|_| ())
                })
                .into_iter()
                .collect()
        },
        move |w, host, _| {
            let section = look::column(w, host, look::CASTLE_GAP);
            part_details(w, section, &v, &e);
            section
        },
    );

    let row = look::wrap_row(w, section);
    let offset_field = labeled_field(w, row, "Plane offset", "0 mm", 80.);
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
    let plane_field = labeled_field(w, row, "Sketch plane", "1", 50.);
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
    let width_field = labeled_field(w, row, "Sketch width", "80 mm", 80.);
    let depth_field = labeled_field(w, row, "Sketch depth", "40 mm", 80.);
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

    let row = look::wrap_row(w, section);
    let height_field = labeled_field(w, row, "Extrusion height", "8 mm", 80.);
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
    let face_field = labeled_field(w, row, "Hole face", "top", 60.);
    let diameter_field = labeled_field(w, row, "Hole diameter", "10 mm", 70.);
    let x_field = labeled_field(w, row, "Hole x", "0 mm", 60.);
    let y_field = labeled_field(w, row, "Hole y", "0 mm", 60.);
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
    let held_field = labeled_field(w, row, "Held face", "left", 60.);
    let at_field = labeled_field(w, row, "Held at", "0, 0, 0 mm", 110.);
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

    let row = look::wrap_row(w, section);
    let feature_field = labeled_field(w, row, "Feature", "", 50.);
    let dimension_field = labeled_field(w, row, "Dimension", "width_mm", 110.);
    let value_field = labeled_field(w, row, "Dimension value", "", 90.);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Edit dimension", move |w| {
            let (feature, name, value) = (
                look::field_text(w, feature_field),
                look::field_text(w, dimension_field),
                look::field_text(w, value_field),
            );
            propose(w, &v, &e, move |history| {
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

    let row = look::wrap_row(w, section);
    let chamfer_field = labeled_field(w, row, "Chamfer edge", "left-front", 90.);
    let distance_field = labeled_field(w, row, "Chamfer distance", "2 mm", 70.);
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
    let removed_field = labeled_field(w, row, "Removed reference", "", 140.);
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
    let repair_field = labeled_field(w, row, "Repair choice", "", 220.);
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
    let command_field = labeled_field(w, row, "Drawing command", "", 240.);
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
    {
        let (v, e) = (view.clone(), editor.clone());
        preview_image(w, section, "Part drawing", DRAWING, move |w| {
            let _ = w.get(e.tick);
            let shared = v.shared(w)?;
            let _ = w.get(shared.turn);
            let (_, history, _) = current(&shared, &e)?;
            let proposal = e.proposal.borrow();
            let previewed = proposal
                .as_ref()
                .filter(|p| p.owner.ptr_eq(&Rc::downgrade(&shared)))
                .map(|p| &p.preview.candidate);
            let (drawing, analysis) = shown_drawing(&history, previewed)?;
            let analysis = analysis.ok()?;
            (!drawing.curves.is_empty()).then(|| drawing_pixels(&drawing, &analysis).into())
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

    let row = look::wrap_row(w, section);
    let step_field = text_field(w, row, "Part STEP", 220., 1024);
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Compare kernels", move |w| {
            compare_kernels(w, &v, &e, step_field)
        });
    }
    {
        let e = editor.clone();
        look::button(w, row, "Cancel kernel comparison", move |w| {
            e.comparison_inputs.borrow_mut().take();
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
        let (v, e) = (view.clone(), editor.clone());
        look::status(w, section, "Kernel comparison", move |w| {
            let text = w.get(e.kernels);
            if let Some((snapshot, file)) = e.comparison_inputs.borrow().as_ref() {
                if let Some(why) = snapshot.stale(w, &v, &e) {
                    return Arc::from(format!("Historical · {why} · Compare kernels again."));
                }
                if w.field_value(step_field)
                    .is_none_or(|(s, _)| s.trim() != file.trim())
                {
                    return Arc::from("Historical · Part STEP changed. Compare kernels again.");
                }
            }
            text
        });
    }

    solids::controls(w, section, view, &editor);

    exchange::controls(w, section, view, &editor);

    materials::controls(w, section, view, &editor);
    loads::controls(w, body, view, &editor);
}

fn preview_image(
    w: &mut World,
    section: NodeIdx,
    name: &'static str,
    size: [u32; 2],
    render: impl FnMut(&mut World) -> Option<Arc<[u8]>> + 'static,
) {
    let pixels = w.memo(render);
    let host = look::column(w, section, 0.);
    look::keyed(
        w,
        host,
        move |w| w.read(pixels).map(|_| ()).into_iter().collect(),
        move |w, parent, _| {
            let picture = w.image_canvas(size);
            let image = w.image(
                parent,
                LayoutStyle::default().fixed(size[0] as f32, size[1] as f32),
                Visual::NONE,
                picture,
                ImageFit::Fill,
            );
            w.semantics(
                image,
                Semantics {
                    role: Role::Image,
                    name: Some(name.into()),
                    ..Default::default()
                },
            );
            w.effect(move |w| {
                if let Some(data) = w.read(pixels) {
                    w.set_image_pixels(picture, size, data);
                }
            });
            image
        },
    );
}

fn part_details(w: &mut World, section: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let (v, e) = (view.clone(), editor.clone());
    preview_image(w, section, "Part section", SECTION, move |w| {
        let _ = w.get(e.tick);
        let shared = v.shared(w)?;
        let _ = w.get(shared.turn);
        let render = |built: &Built| (built.solid.volume_mm3 > 0.).then(|| section_pixels(Some(built)));
        if let Some(proposal) = e.proposal.borrow().as_ref()
            && proposal.owner.ptr_eq(&Rc::downgrade(&shared))
            && let Ok(preview) = &proposal.preview.after
        {
            return render(preview);
        }
        let (_, history, _) = current(&shared, &e)?;
        render(&cad::evaluate(&history).ok()?)
    });
    status(
        w,
        section,
        view,
        editor,
        "Part features",
        |_, _, part| match part {
            None => "no part".to_owned(),
            Some((_, history, _)) => features_text(&history),
        },
    );
    status(
        w,
        section,
        view,
        editor,
        "Part planes",
        |_, editor, part| {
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
                        .map_or("unresolved".to_owned(), |p| {
                            format!("z = {} mm", number(p[2]))
                        });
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
        },
    );
    let (v, e) = (view.clone(), editor.clone());
    let measures = w.memo(move |w| {
        let _ = w.get(e.tick);
        let Some(shared) = v.shared(w) else {
            return None;
        };
        let _ = w.get(shared.turn);
        let (path, history, _) = current(&shared, &e)?;
        let result = match cad::evaluate(&history) {
            Err(failures) => (
                format!("The accepted part fails: {}", cad::describe(&failures)),
                "Volume unavailable".to_owned(),
            ),
            Ok(built) if !built.has_body() => (
                "Constrain a sketch on a plane and extrude it.".to_owned(),
                "no body yet".to_owned(),
            ),
            Ok(built) if built.solid.volume_mm3 > 0. => (
                solid_text(&built),
                format!("{} mm³ accepted", number(built.solid.volume_mm3)),
            ),
            Ok(built) => {
                let volume = e.solids.measured_volume(w, &v, &e).or_else(|| {
                    exchange::checked_record(
                        &shared.session.borrow(),
                        lince_world::cad::exchange::part_of(&path)?,
                        &history,
                    )
                    .ok()
                    .map(|record| record.mass().0)
                });
                match volume {
                    Some(volume) => (
                        format!("Kernel measurement · {} body(ies)", built.bodies.len()),
                        format!("{} mm³ measured", number(volume)),
                    ),
                    None => (
                        "Choose Evaluate solids to measure this part.".to_owned(),
                        "Volume pending".to_owned(),
                    ),
                }
            }
        };
        Some(result)
    });
    value(w, section, "Solid properties", move |w| {
        Arc::from(w.read(measures).map(|pair| pair.0).unwrap_or_default())
    });
    value(w, section, "Part volume", move |w| {
        Arc::from(w.read(measures).map(|pair| pair.1).unwrap_or_default())
    });
    value_line(
        w,
        section,
        view,
        editor,
        "Bracket reference",
        |_, _, part| {
            let Some((_, history, _)) = part else {
                return "no part".to_owned();
            };
            bracket_reference(&history)
        },
    );
    status(w, section, view, editor, "Part mounts", |_, _, part| {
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
}

fn compare_kernels(w: &mut World, view: &Rc<Castle>, editor: &Rc<Editor>, step_field: NodeIdx) {
    editor.comparison_inputs.borrow_mut().take();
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
    let file = look::field_text(w, step_field);
    let step = match read_step(&file) {
        Ok(step) => step,
        Err(why) => return refuse(w, format!("Refused: {why}.")),
    };
    let cancel = match Cancel::new() {
        Ok(cancel) => Arc::new(cancel),
        Err(e) => return refuse(w, format!("Refused: no cancel handle ({e}).")),
    };
    let snapshot = match exchange::Snapshot::part(&shared, &path) {
        Ok(snapshot) => snapshot,
        Err(why) => return refuse(w, why),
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
            if e.comparing
                .borrow_mut()
                .take()
                .is_none_or(|cancel| cancel.is_cancelled())
            {
                return w.set(e.kernels, Arc::from("Comparison cancelled."));
            }
            let text = match outcome {
                Ok(text) => {
                    *e.comparison_inputs.borrow_mut() = Some((snapshot, file));
                    format!("{path} · {text}")
                }
                Err(why) => format!("{path} · no comparison: {why}"),
            };
            w.set(e.kernels, Arc::from(text));
        },
    );
}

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

fn summary(comparison: &Comparison, plate: &Sketch, analytic: &Analytic) -> String {
    let mut parts = vec![plate_text(plate, analytic)];
    if comparison.records.is_empty() {
        parts.push("No engine qualified. Check the comparison adapters beside Lince, including lince-cad-brepkit for Brepkit.".into());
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
    parts.push(format!(
        "{} · released evaluator {}",
        kernels::select(comparison),
        kernels::RELEASED_DRIVER
    ));
    parts.join(" | ")
}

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

const VOLUME_MM3: f64 = 0.01;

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
                owner: Rc::downgrade(&shared),
                path,
                base,
                preview,
                import: None,
            });
            editor.bump(w);
            view.say(w, format!("Previewed, not accepted: {text}"));
        }
        Err(e) => {
            view.say(w, format!("Refused: {e}. The part is unchanged."));
        }
    }
}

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
    if !proposal.current(&shared) {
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
    let edit = if let Some(source) = &proposal.import {
        let session = shared.session.borrow();
        if let Err(why) = source.check(&session, &proposal.path) {
            drop(session);
            editor.proposal.borrow_mut().take();
            editor.bump(w);
            return view.say(w, format!("Not accepted: {why}"));
        }
        match source.edit(&session) {
            Some(source) => Edit::Batch(vec![source, part]),
            None => part,
        }
    } else {
        part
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

#[derive(Clone, PartialEq)]
struct Finding {
    name: &'static str,
    path: String,
    text: String,
}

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

fn text_field(w: &mut World, row: NodeIdx, name: &str, width: f32, limit: usize) -> NodeIdx {
    let column = look::form_column(w, row, width.clamp(116., 260.));
    look::field(w, column, name, "", limit)
}

fn labeled_field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    let column = look::form_column(w, row, width.max(116.));
    look::field(w, column, name, initial, 64)
}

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

fn length(text: &str) -> Result<Parameter, String> {
    Parameter::typed(text, "mm").map_err(|e| e.to_string())
}

fn dimension(text: &str) -> Result<Parameter, String> {
    if text.trim().ends_with("deg") {
        Parameter::typed(text, "deg").map_err(|e| e.to_string())
    } else {
        length(text)
    }
}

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

fn open_drawing(history: &History) -> Option<FeatureId> {
    history
        .features
        .iter()
        .rev()
        .find(|f| f.kind == FeatureKind::Drawing && !f.suppressed)
        .map(|f| f.id)
}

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

fn drawing_pixels(d: &sketch::Drawing, a: &sketch::Analysis) -> Vec<u8> {
    let [wd, ht] = DRAWING;
    let mut px = vec![0u8; (wd * ht * 4) as usize];
    for pixel in px.chunks_mut(4) {
        pixel.copy_from_slice(&[32, 36, 40, 255]);
    }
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

fn feature_number(text: &str) -> Option<FeatureId> {
    let digits = text.trim().trim_start_matches("feature").trim();
    digits.parse::<u32>().ok().map(FeatureId)
}

fn first_plane(history: &History) -> Option<FeatureId> {
    history
        .features
        .iter()
        .find(|f| f.kind == FeatureKind::Plane && !f.suppressed)
        .map(|f| f.id)
}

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

fn section_pixels(built: Option<&Built>) -> Arc<[u8]> {
    use lince_world::cad::solid::Step;

    let [width, height] = SECTION.map(|v| v as usize);
    let empty = [32u8, 36, 40, 255];
    let mut pixels = empty.repeat(width * height);
    let Some(b) = built.filter(|b| b.solid.volume_mm3 > 0.) else {
        return pixels.into();
    };
    let [ex, ey, ez] = b.solid.extent_mm;
    let scale = (232. / (ex[1] - ex[0])).min(82. / (ez[1] - ez[0]));
    let cx = (ex[0] + ex[1]) / 2.;
    let ys = b
        .solid
        .holes
        .first()
        .map_or((ey[0] + ey[1]) / 2., |h| h.centre_mm[1]);
    let at = |x: f64| ((x - cx) * scale + 127.5).ceil().clamp(0., width as f64) as usize;
    let z = |y: usize| ez[0] + (89.5 - y as f64) / scale;
    let mut paint = |row: usize, lo: f64, hi: f64, material: bool| {
        let range = (row * width + at(lo)) * 4..(row * width + at(hi)) * 4;
        let colour = if material { [90, 173, 189, 255] } else { empty };
        for pixel in pixels[range].chunks_exact_mut(4) {
            pixel.copy_from_slice(&colour);
        }
    };
    let plate = b.bodies.first().copied().map(cad::body_key);
    for step in &b.program.steps {
        match step {
            Step::Extrude {
                body,
                frame,
                region,
                height_mm,
                top_scale,
            } => {
                let material = plate.as_ref() == Some(body);
                let outline = region.outer.polyline();
                let mut crossings = Vec::new();
                for row in 0..height {
                    let t = (z(row) - frame.origin[2]) / height_mm;
                    if !(0. ..=1.).contains(&t) {
                        continue;
                    }
                    let factor = 1. + (top_scale - 1.) * t;
                    let y = (ys - frame.origin[1]) / factor;
                    crossings.clear();
                    for pair in outline.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        if (a[1] > y) != (b[1] > y) {
                            let x = a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                            crossings.push(frame.origin[0] + x * factor);
                        }
                    }
                    crossings.sort_by(f64::total_cmp);
                    for pair in crossings.chunks_exact(2) {
                        paint(row, pair[0], pair[1], material);
                    }
                }
            }
            Step::Hole {
                origin,
                direction,
                diameter_mm,
                depth_mm,
                ..
            } => {
                let half = (diameter_mm / 2.).powi(2) - (ys - origin[1]).powi(2);
                if half <= 0. {
                    continue;
                }
                let dx = half.sqrt();
                for row in 0..height {
                    let distance = (z(row) - origin[2]) * direction[2];
                    if distance >= 0. && depth_mm.is_none_or(|depth| distance <= depth) {
                        paint(row, origin[0] - dx, origin[0] + dx, false);
                    }
                }
            }
            _ => {}
        }
    }
    pixels.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_section_shows_blind_drill_direction_and_the_remaining_pocket_floor() {
        let mm = |v| Parameter::of(v, "mm").unwrap();
        let mut part = cad::plate(80., 40., 8., 4.).unwrap();
        let bottom = cad::Reference::new(FeatureId(3), "face", "bottom");
        part.features[3].inputs = vec![bottom];
        part.features[3]
            .parameters
            .insert("depth_mm".into(), mm(2.));
        let visible = |part: &History, x: usize, y: usize| {
            let pixels = section_pixels(Some(&cad::rebuild(part).unwrap()));
            pixels[4 * (y * SECTION[0] as usize + x)] == 90
        };
        assert!(!visible(&part, 127, 86));
        assert!(visible(&part, 127, 78));
        part.push(
            FeatureKind::Shell,
            vec![cad::Reference::new(FeatureId(3), "face", "top")],
            BTreeMap::from([("thickness_mm".into(), mm(2.))]),
        )
        .unwrap();
        assert!(!visible(&part, 127, 86));
        assert!(visible(&part, 160, 86));
        assert!(!visible(&part, 160, 78));
        assert!(visible(&part, 241, 78));
    }

    fn part_edit(path: &str, history: &History) -> Edit {
        Edit::Part {
            path: path.to_owned(),
            features: history.to_json(),
        }
    }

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

        assert!(writer(&part_edit("mechanical/../carrier.json", &part), &staged).is_err());
        assert!(writer(&part_edit("assembly/carrier.json", &part), &staged).is_err());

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
        let px = drawing_pixels(&d, &a);
        let colour = |x: usize, y: usize| {
            let at = 4 * (y * DRAWING[0] as usize + x);
            [px[at], px[at + 1], px[at + 2]]
        };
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

    #[test]
    fn compare_kernels_uses_the_open_part_and_refuses_other_shapes() {
        let carrier = cad::plate(100., 40., 8., 10.).expect("a plate part");
        let (plate, analytic) = trial_plate(&carrier).expect("a plain plate");
        assert_eq!(
            (plate.width, plate.depth, plate.height, plate.bore),
            (100., 40., 8., 10.)
        );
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
        assert!(text.contains("No engine qualified"), "{text}");
    }
}
