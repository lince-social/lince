//! The Dimensioned solid Castle: a part editor whose saved state is a native part — an ordered
//! feature history (`ailuros.features/1`, the setting `part.features`) — not one bracket sketch.
//!
//! **Existing brackets migrate.** A Dimensioned solid saved before parts existed holds only its
//! accepted bracket (`bracket.solid`); opening it turns that bracket into an editable part
//! ([`bracket_history::carrier`]), lofted, rounded and shelled ones included, and saves the part
//! from then on. A new one starts as the default bracket's part.
//!
//! **The analytic bracket stays the independent reference.** The bracket fields and `Accept
//! solid` write onto the part's own features without renumbering them ([`bracket_history::follow`])
//! and run the analytic bracket worker; the change is kept only when the part's rebuilt volume is
//! the analytic bracket's. `Apply feature edit` edits any parameter of any feature, or a named
//! dimension (`2/depth_mm=48 mm`, `width_mm=100`), previewed first: while the part still reads as a
//! bracket the analytic bracket is rebuilt and compared again; once the edit takes it out of the
//! family, `Part features` says it has no analytic reference and the IFC bracket export, which
//! writes brackets only, is cleared.
//!
//! **The part's own feature sequence.** `Approve part worker · its features` rebuilds the saved
//! part feature by feature in confined workers ([`bracket_history::PartRebuild`]), from the
//! latest checkpoint its previous run left.
mod ifc;
mod review;
use crate::store::{ComponentKinds, Entry};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.bracket_editor",
    name: "Dimensioned solid",
    description: "Edit a constrained bracket, compare its solid and mesh volumes, and inspect its section.",
    size: [780., 820.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.bracket_editor.seeded",
    seed_ops: |_, _| vec![],
};
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    open(w, item, title, settings, pid);
    true
}
use lince_content::{
    image::ImageFit,
    reactive::RtExt,
    style::{LayoutStyle, Sizing, Visual},
};
use lince_controls::{
    look,
    slider::{SliderDef, slider},
};
use lince_laboratory::bracket::{METHOD, Sketch, Solid, TOL_MM, history as bracket_history};
use lince_world::cad::{edit as part_edit, history as part};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
const DEFAULT: Sketch = Sketch {
    width: 80.,
    depth: 40.,
    height: 8.,
    bore: 10.,
    fillet: 0.,
    shell: 0.,
    top_scale: 1.,
};
// Show the XZ section through the centre of the bore. The slider updates only this view.
fn section(s: Sketch) -> Arc<[u8]> {
    let mut pixels = vec![0u8; 256 * 96 * 4];
    let scale = (232. / (s.width * s.top_scale.max(1.))).min(82. / s.height);
    for y in 0..96 {
        let z = (89.5 - y as f64) / scale;
        for x in 0..256 {
            let pos = ((x as f64 - 127.5) / scale).abs();
            let f = 1. + (s.top_scale - 1.) * z / s.height;
            let inner = if s.shell > 0. && z > s.shell {
                s.width / 2. - s.shell
            } else {
                s.bore / 2.
            };
            let colour = if z >= 0. && z <= s.height && pos >= inner * f && pos <= s.width * f / 2.
            {
                [90, 173, 189, 255]
            } else {
                [32, 36, 40, 255]
            };
            let start = 4 * (256 * y + x);
            pixels[start..start + 4].copy_from_slice(&colour);
        }
    }
    pixels.into()
}
fn describe(s: &Solid) -> String {
    format!(
        "Fixed origin and axes · 0 free sketch dimensions\nSketch → extrude → bore → corner fillet → pocket shell → scaled loft\nHole Ø{} mm · thickness {} mm · exact {:.5} mm³ · tessellated {:.5} mm³ · error {:.5} mm³\nCentroid z {:.4} mm · midsection {:.4} mm² · {} mapped facets (outer, base, bore, ledge, wall, top)",
        s.sketch.bore,
        s.sketch.height,
        s.exact_mm3,
        s.mesh_mm3,
        (s.exact_mm3 - s.mesh_mm3).abs(),
        s.centroid_z,
        s.sketch
            .section_area(s.sketch.height / 2.)
            .unwrap_or_default(),
        s.triangles.len()
    )
}
/// The setting holding the part's feature history.
const PART: &str = "part.features";
/// 04's absolute volume limit between the part and the analytic bracket.
const VOLUME_MM3: f64 = 0.01;

/// The part a Dimensioned solid opens with.
struct Opened {
    /// The part's file. A saved one is kept byte for byte, even unreadable, until an edit
    /// replaces it; empty only when not even the default bracket became a part.
    file: Vec<u8>,
    /// The analytic bracket accepted for this part, while the part still is that bracket.
    reference: Option<Solid>,
    note: String,
}

/// Reads a Dimensioned solid's settings: its saved part, or else its saved bracket migrated to an
/// editable part, or else the default bracket's part.
fn opened(settings: &[(Text, Value)]) -> Opened {
    let bytes = |key: &str| {
        settings.iter().find_map(|(k, v)| match v {
            Value::Bytes(bytes) if &**k == key => Some(bytes.to_vec()),
            _ => None,
        })
    };
    let retained = bytes("bracket.solid")
        .and_then(|b| serde_json::from_slice::<Solid>(&b).ok())
        .filter(|s| s.sketch.validate().is_ok());
    if let Some(file) = bytes(PART) {
        return match part::from_json(&file) {
            Ok(history) => {
                let sketch = bracket_history::bracket_of(&history).ok();
                Opened {
                    note: part_text(&history),
                    reference: retained.filter(|s| Some(s.sketch) == sketch),
                    file,
                }
            }
            Err(e) => Opened {
                note: format!(
                    "The saved part cannot be read ({e}). It is kept unchanged until an edit \
                     replaces it."
                ),
                reference: None,
                file,
            },
        };
    }
    let (sketch, how) = match &retained {
        Some(solid) => (solid.sketch, "Migrated the saved bracket to an editable part"),
        None => (DEFAULT, "A new part from the default bracket"),
    };
    match bracket_history::carrier(sketch) {
        Ok(history) => Opened {
            file: history.to_json(),
            note: format!("{how} · {}", part_text(&history)),
            reference: retained,
        },
        Err(e) => Opened {
            file: Vec::new(),
            note: format!("The bracket cannot become a part: {e}"),
            reference: retained,
        },
    }
}

/// The part as `Part features` reads it: its volume, its features and its analytic reference.
fn part_text(history: &part::History) -> String {
    let built = match part::rebuild(history) {
        Ok(built) => built,
        Err(failures) => {
            return format!(
                "{} features · the part fails: {}",
                history.features.len(),
                part::describe(&failures)
            );
        }
    };
    let reference = match bracket_history::bracket_of(history) {
        Err(why) => format!("no analytic reference: the part is not a bracket ({why})"),
        Ok(sketch) => match sketch.volume_mm3() {
            Ok(exact) => format!(
                "analytic bracket {} mm³ · {} within {} mm³",
                part_edit::number(exact),
                if (built.solid.volume_mm3 - exact).abs() <= VOLUME_MM3 {
                    "agrees"
                } else {
                    "DISAGREES"
                },
                part_edit::number(VOLUME_MM3)
            ),
            Err(e) => format!("no analytic reference: {e}"),
        },
    };
    let features = history
        .features
        .iter()
        .map(|f| {
            let parameters = f
                .parameters
                .iter()
                .map(|(name, p)| format!("{name}={}", p.text))
                .collect::<Vec<_>>()
                .join(" ");
            let suppressed = if f.suppressed { " (suppressed)" } else { "" };
            format!("{} {} {parameters}{suppressed}", f.id.0, f.kind.word())
        })
        .collect::<Vec<_>>()
        .join(" | ");
    format!(
        "{} mm³ part · {} features · {reference}\n{features}",
        part_edit::number(built.solid.volume_mm3),
        history.features.len()
    )
}

/// The analytic bracket and the part agree, or why they do not.
fn agree(history: &part::History, solid: &Solid) -> Result<(), String> {
    let built = part::rebuild(history).map_err(|f| part::describe(&f))?;
    if (built.solid.volume_mm3 - solid.exact_mm3).abs() > VOLUME_MM3 {
        return Err(format!(
            "the part's features rebuild to {} mm³, not the analytic bracket's {} mm³; nothing was \
             accepted",
            part_edit::number(built.solid.volume_mm3),
            part_edit::number(solid.exact_mm3)
        ));
    }
    Ok(())
}

/// What the editor keeps of its part and its analytic reference, saved together.
#[derive(Clone)]
struct Held {
    file: Rc<RefCell<Vec<u8>>>,
    accepted: Rc<RefCell<Option<Solid>>>,
    /// What `Part features` last said, so a redrawn panel says it again.
    note: Rc<RefCell<String>>,
}

impl Held {
    fn part(&self) -> Result<part::History, String> {
        part::from_json(&self.file.borrow())
            .map_err(|e| format!("the saved part cannot be read: {e}"))
    }
    /// Keeps `history` as the part and `reference` as its analytic bracket.
    fn commit(&self, history: &part::History, reference: Option<Solid>) -> String {
        *self.file.borrow_mut() = history.to_json();
        *self.accepted.borrow_mut() = reference;
        let note = part_text(history);
        *self.note.borrow_mut() = note.clone();
        note
    }
}

fn open(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let Opened {
        file,
        reference,
        note,
    } = opened(settings);
    let initial = file_sketch(&file)
        .or(reference.as_ref().map(|s| s.sketch))
        .unwrap_or(DEFAULT);
    let message = reference
        .as_ref()
        .map(describe)
        .unwrap_or_else(|| "Bracket preview · accept to evaluate in a confined worker".into());
    let held = Held {
        file: Rc::new(RefCell::new(file)),
        accepted: Rc::new(RefCell::new(reference)),
        note: Rc::new(RefCell::new(note)),
    };
    let saved = held.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            let mut out = Vec::new();
            if let Some(v) = saved
                .accepted
                .borrow()
                .as_ref()
                .and_then(|s| serde_json::to_vec(s).ok())
            {
                out.push(("bracket.solid".into(), Value::Bytes(v.into())));
            }
            let file = saved.file.borrow();
            if !file.is_empty() {
                out.push((PART.into(), Value::Bytes(file.clone().into())));
            }
            out
        }),
    );
    let caption = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let note = held.note.borrow().clone();
            controls(w, item, root, &caption, &message, &note, initial, &held, pid);
        }),
    );
}

/// The bracket a saved part file still is.
fn file_sketch(file: &[u8]) -> Option<Sketch> {
    part::from_json(file)
        .ok()
        .and_then(|h| bracket_history::bracket_of(&h).ok())
}

fn controls(
    w: &mut World,
    item: ItemId,
    root: lince_content::rows::NodeIdx,
    caption: &str,
    message: &str,
    note: &str,
    initial: Sketch,
    held: &Held,
    pid: Pid,
) {
    let accepted = &held.accepted;
    let frame = look::castle_frame(w, root, caption);
    let body = w.node(
        frame,
        lince_content::rows::NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(5.)
            .scroll_y(),
        Visual::NONE,
    );
    let status = w.signal(Arc::<str>::from(message));
    let part_status = w.signal(Arc::<str>::from(note));
    let height = w.signal(initial.height);
    let preview = w.signal(initial);
    let key = w.image_from_bytes(Arc::from(
        &include_bytes!("../../../laboratory/data/bracket-preview.png")[..],
    ));
    w.image(
        body,
        LayoutStyle::default().fixed(256., 96.),
        Visual::NONE,
        key,
        ImageFit::Fill,
    );
    w.effect(move |w| {
        let mut sketch = w.get(preview);
        sketch.height = w.get(height);
        w.set_image_pixels(key, [256, 96], section(sketch));
    });
    if !w.is_inert(item) {
        let row = look::row(w, body, 4.);
        let inputs = [
            ("Width", initial.width),
            ("Depth", initial.depth),
            ("Bore diameter", initial.bore),
            ("Corner radius", initial.fillet),
            ("Shell wall/floor", initial.shell),
            ("Top scale", initial.top_scale),
        ]
        .map(|(name, v)| {
            let col = look::column(w, row, 2.);
            look::label(w, col, look::SMALL, look::MUTED, name);
            look::input(
                w,
                col,
                LayoutStyle::default().w(Sizing::Fixed(70.)),
                name,
                &v.to_string(),
                32,
            )
        });
        let _ = slider(
            w,
            body,
            "Extrusion (mm)",
            SliderDef::new(0.1, 100., 0.1, 1, " mm"),
            height,
        );
        let row = look::row(w, body, 4.);
        let duplicate = look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(130.)),
            "Optional second width constraint",
            "",
            32,
        );
        step_reader(w, body);
        kernel_controls(w, body, held.file.clone());
        ifc::controls(w, body, pid, accepted);
        let serial = Rc::new(Cell::new(0u64));
        let capture = held.clone();
        look::button(w, row, "Accept solid", move |w| {
            let generation = serial.get().wrapping_add(1);
            serial.set(generation);
            let candidate = (|| -> Result<Sketch, String> {
                let vals = inputs
                    .iter()
                    .map(|&f| {
                        look::field_text(w, f)
                            .parse::<f64>()
                            .map_err(|_| "expected a number")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let second = look::field_text(w, duplicate);
                if !second.is_empty() {
                    let second: f64 = second.parse().map_err(|_| "invalid redundant constraint")?;
                    if !second.is_finite() || (second - vals[0]).abs() > TOL_MM {
                        return Err(format!(
                            "overconstrained sketch: conflicting width measurements at {TOL_MM} mm tolerance"
                        ));
                    }
                }
                let s = Sketch {
                    width: vals[0],
                    depth: vals[1],
                    height: w.get(height),
                    bore: vals[2],
                    fillet: vals[3],
                    shell: vals[4],
                    top_scale: vals[5],
                };
                s.validate()?;
                Ok(s)
            })();
            let s = match candidate {
                Ok(s) => s,
                Err(e) => {
                    w.set(status, e.into());
                    return;
                }
            };
            // The fields write onto the part's own features; a part that is no longer a bracket
            // is edited by its features alone.
            let followed = match capture
                .part()
                .and_then(|current| bracket_history::follow(&current, s))
            {
                Ok(followed) => followed,
                Err(e) => {
                    w.set(
                        status,
                        Arc::from(format!(
                            "Not accepted: {e}. Edit the part with Apply feature edit."
                        )),
                    );
                    return;
                }
            };
            w.set(preview, s);
            w.set(status, Arc::from("Evaluating bracket in M8"));
            let serial = serial.clone();
            let saved = capture.clone();
            crate::study_waiter::wait(
                w,
                move || {
                    let input = serde_json::to_vec(&s).map_err(|e| e.to_string())?;
                    let answer = super::panel::material_file::run_method(METHOD, input)?;
                    serde_json::from_slice::<Solid>(&answer).map_err(|e| e.to_string())
                },
                move |w, result| {
                    if generation != serial.get() || w.peek(status).is_none() {
                        return;
                    }
                    match result.and_then(|solid| agree(&followed, &solid).map(|()| solid)) {
                        Ok(solid) => {
                            w.set(status, Arc::from(describe(&solid)));
                            let note = saved.commit(&followed, Some(solid));
                            if w.peek(part_status).is_some() {
                                w.set(part_status, Arc::from(note));
                            }
                        }
                        Err(e) => w.set(status, Arc::from(e)),
                    }
                },
            );
        });
        feature_edit(w, body, held, status, part_status, preview, height, inputs);
    }
    look::status(w, body, "Solid properties", move |w| w.get(status));
    look::status(w, body, "Part features", move |w| w.get(part_status));
}

/// `Feature edit` and `Apply feature edit`: one parameter of one feature, or one named dimension,
/// previewed on a copy of the part and kept only when the preview is acceptable and, while the
/// part is a bracket, the analytic bracket rebuilt for it agrees.
#[allow(clippy::too_many_arguments)]
fn feature_edit(
    w: &mut World,
    body: lince_content::rows::NodeIdx,
    held: &Held,
    status: lince_content::reactive::Signal<Arc<str>>,
    part_status: lince_content::reactive::Signal<Arc<str>>,
    preview: lince_content::reactive::Signal<Sketch>,
    height: lince_content::reactive::Signal<f64>,
    inputs: [lince_content::rows::NodeIdx; 6],
) {
    let row = look::row(w, body, 4.);
    let field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Feature edit",
        "",
        128,
    );
    let serial = Rc::new(Cell::new(0u64));
    let held = held.clone();
    look::button(w, row, "Apply feature edit", move |w| {
        let generation = serial.get().wrapping_add(1);
        serial.set(generation);
        let typed = look::field_text(w, field);
        let candidate = (|| -> Result<part::History, String> {
            let current = held.part()?;
            let change = part_edit::parse_edit(&current, &typed).map_err(|e| e.to_string())?;
            let previewed = part_edit::preview(&current, &change).map_err(|e| e.to_string())?;
            if !previewed.acceptable() {
                return Err(previewed.to_string());
            }
            Ok(previewed.candidate)
        })();
        let candidate = match candidate {
            Ok(candidate) => candidate,
            Err(e) => {
                w.set(
                    part_status,
                    Arc::from(format!("Not accepted: {e}. The part is unchanged.")),
                );
                return;
            }
        };
        let sketch = match bracket_history::bracket_of(&candidate) {
            Ok(sketch) => sketch,
            Err(_) => {
                // No longer a bracket: no analytic reference, and no bracket to export.
                let note = held.commit(&candidate, None);
                w.set(part_status, Arc::from(note));
                w.set(
                    status,
                    Arc::from("The part is no longer a bracket: no analytic solid is accepted."),
                );
                return;
            }
        };
        w.set(part_status, Arc::from("Evaluating the analytic bracket in M8"));
        let (serial, held) = (serial.clone(), held.clone());
        crate::study_waiter::wait(
            w,
            move || {
                let input = serde_json::to_vec(&sketch).map_err(|e| e.to_string())?;
                let answer = super::panel::material_file::run_method(METHOD, input)?;
                serde_json::from_slice::<Solid>(&answer).map_err(|e| e.to_string())
            },
            move |w, result| {
                if generation != serial.get() || w.peek(part_status).is_none() {
                    return;
                }
                match result.and_then(|solid| agree(&candidate, &solid).map(|()| solid)) {
                    Ok(solid) => {
                        w.set(status, Arc::from(describe(&solid)));
                        let note = held.commit(&candidate, Some(solid));
                        w.set(part_status, Arc::from(note));
                        // The bracket fields and the section follow the part.
                        for (n, value) in inputs.into_iter().zip([
                            sketch.width,
                            sketch.depth,
                            sketch.bore,
                            sketch.fillet,
                            sketch.shell,
                            sketch.top_scale,
                        ]) {
                            w.set_field_text(n, &value.to_string());
                        }
                        w.set(height, sketch.height);
                        w.set(preview, sketch);
                    }
                    Err(e) => w.set(
                        part_status,
                        Arc::from(format!("Not accepted: {e}. The part is unchanged.")),
                    ),
                }
            },
        );
    });
}

fn step_reader(w: &mut World, body: lince_content::rows::NodeIdx) {
    use lince_laboratory::bracket::exchange;
    use std::io::Read;
    let row = look::row(w, body, 4.);
    let path = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Triangular STEP path in mm (blank for fixture)",
        "",
        1024,
    );
    let result = w.signal(Arc::<str>::from(""));
    let serial = Rc::new(Cell::new(0u64));
    look::button(w, row, "Inspect and heal STEP", move |w| {
        let filename = look::field_text(w, path);
        let generation = serial.get().wrapping_add(1);
        serial.set(generation);
        let serial = serial.clone();
        w.set(result, Arc::from("Inspecting faceted solid in M8"));
        crate::study_waiter::wait(
            w,
            move || {
                let bytes = if filename.trim().is_empty() {
                    exchange::EXAMPLE.to_vec()
                } else {
                    let file = std::fs::File::open(filename.trim()).map_err(|e| e.to_string())?;
                    let mut bytes = Vec::new();
                    file.take(1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|e| e.to_string())?;
                    bytes
                };
                let answer = super::panel::material_file::run_method(exchange::METHOD, bytes)?;
                String::from_utf8(answer).map_err(|e| e.to_string())
            },
            move |w, r| {
                if serial.get() == generation && w.peek(result).is_some() {
                    w.set(result, Arc::from(r.unwrap_or_else(|e| e)));
                }
            },
        );
    });
    look::status(w, body, "STEP healing", move |w| w.get(result));
}

/// Separate from the accepted editor solid. No external kernel is selected on
/// opening the editor. Each comparison requires a deliberate owner action.
fn kernel_controls(
    w: &mut World,
    body: lince_content::rows::NodeIdx,
    file: Rc<RefCell<Vec<u8>>>,
) {
    use lince_laboratory::bracket::{
        history::{self, PartRebuild, Rebuild},
        kernels,
    };
    use lince_worker::{Cancel, Launcher};
    use std::io::Read;
    let result=w.signal(Arc::<str>::from("Kernel selection pending · OCCT, truck, monstertruck, SolidCraft with truck patches, arris and brepkit require installed adapters. IFC exchange is separate."));
    let row = look::wrap_row(w, body);
    let path = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(230.)),
        "Third-party STEP for comparison",
        "",
        1024,
    );
    let running = Rc::new(RefCell::new(None::<Arc<Cancel>>));
    let stop = running.clone();
    w.on_cleanup(move |_| {
        if let Some(cancel) = stop.borrow_mut().take() {
            cancel.cancel();
        }
    });
    let page = w.signal(0usize);
    let rebuild = Rc::new(RefCell::new(None::<Rebuild>));
    let study = review::controls(w, body);
    for (label, edit) in [
        ("Approve kernel comparison", None),
        ("Approve bracket worker · 10 features", Some(false)),
        ("Approve feature 10 edit · bore 16 mm", Some(true)),
    ] {
        let study = study.clone();
        let running = running.clone();
        let rebuild = rebuild.clone();
        look::button(w, row, label, move |w| {
            if running.borrow().is_some() {
                return;
            }
            if edit == Some(true)
                && rebuild
                    .borrow()
                    .as_ref()
                    .is_none_or(|r| r.accepted().solid.sketch.bore != 14.)
            {
                w.set(
                    result,
                    Arc::from("Build the ten-feature bracket with its 14 mm bore first."),
                );
                return;
            }
            let cancel = match Cancel::new() {
                Ok(c) => Arc::new(c),
                Err(e) => {
                    w.set(result, Arc::from(e.to_string()));
                    return;
                }
            };
            *running.borrow_mut() = Some(cancel.clone());
            let filename = look::field_text(w, path).to_string();
            // Keep the accepted generation until the reply reaches Content.
            // Only the checkpoint table is copied, never the solid meshes.
            let mut current = rebuild.borrow().clone();
            let study = study.clone();
            let running = running.clone();
            let rebuild = rebuild.clone();
            w.set(
                result,
                Arc::from("CAD study running under the worker limits…"),
            );
            crate::study_waiter::wait(
                w,
                move || {
                    let mut evidence = None;
                    let report = (|| -> Result<String, String> {
                        if let Some(edit) = edit {
                            let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
                            let launcher = Launcher::this_program(scratch.path())
                                .map_err(|e| e.to_string())?;
                            if current.is_none() {
                                current = Some(Rebuild::new(history::BRACKET)?);
                            }
                            let history = current.as_mut().ok_or("No bracket history")?;
                            let mut features = history::features();
                            if edit {
                                features[9] = b"bore=16".to_vec();
                            }
                            let count = history.rebuild(&features, &launcher, &cancel)?;
                            let (stride, checkpoints, bytes) = history.stats();
                            let solid = &history.accepted().solid;
                            return Ok(format!(
                                "Bracket worker · {} evaluations · spacing {stride} · {checkpoints} checkpoints · {bytes} retained bytes · bore {} mm · {:.6} mm³",
                                count, solid.sketch.bore, solid.exact_mm3
                            ));
                        }
                        if filename.trim().is_empty() {
                            return Err("Choose a third-party STEP file first.".into());
                        }
                        let mut step = Vec::new();
                        std::fs::File::open(crate::place_form::path(&filename))
                            .map_err(|e| e.to_string())?
                            .take(32 * 1024 * 1024 + 1)
                            .read_to_end(&mut step)
                            .map_err(|e| e.to_string())?;
                        let comparison = kernels::compare_approved(&step, &cancel)?;
                        let text = comparison.lines.join("\n");
                        evidence = Some(comparison);
                        Ok(text)
                    })();
                    (current, report, evidence)
                },
                move |w, (current, report, evidence)| {
                    let Some(token) = running.borrow_mut().take() else {
                        return;
                    };
                    let report = review::publish(&token, report, || {
                        if let Some(c) = evidence {
                            study.install(w, c);
                        } else {
                            *rebuild.borrow_mut() = current;
                        }
                    });
                    let status = match report {
                        Ok(s) => s,
                        Err(e) => rebuild.borrow().as_ref().map_or_else(
                            || e.clone(),
                            |r| {
                                format!(
                                    "{e} · retained bracket bore {} mm · {} checkpoints",
                                    r.accepted().solid.sketch.bore,
                                    r.stats().1
                                )
                            },
                        ),
                    };
                    if w.peek(result).is_some() {
                        w.set(page, 0);
                        w.set(result, Arc::from(status));
                    }
                },
            );
        });
    }
    // The saved part's own features, rebuilt step by step in confined workers.
    let chain = Rc::new(RefCell::new(None::<PartRebuild>));
    {
        let running = running.clone();
        look::button(w, row, "Approve part worker · its features", move |w| {
            if running.borrow().is_some() {
                return;
            }
            let full = match part::from_json(&file.borrow()) {
                Ok(full) => full,
                Err(e) => {
                    w.set(
                        result,
                        Arc::from(format!("The saved part cannot be read: {e}")),
                    );
                    return;
                }
            };
            let cancel = match Cancel::new() {
                Ok(c) => Arc::new(c),
                Err(e) => {
                    w.set(result, Arc::from(e.to_string()));
                    return;
                }
            };
            *running.borrow_mut() = Some(cancel.clone());
            // Only the checkpoint table is copied; the accepted chain stays until the reply.
            let mut current = chain.borrow().clone();
            let (running, chain) = (running.clone(), chain.clone());
            w.set(
                result,
                Arc::from("Part worker running under the worker limits…"),
            );
            crate::study_waiter::wait(
                w,
                move || {
                    let report = (|| -> Result<String, String> {
                        let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
                        let launcher = Launcher::this_program(scratch.path())
                            .map_err(|e| e.to_string())?;
                        if current.is_none() {
                            current = Some(PartRebuild::new(&full)?);
                        }
                        let rebuild = current.as_mut().ok_or("No part chain")?;
                        let count = rebuild.rebuild(&full, &launcher, &cancel)?;
                        // The chain's product is the part's own direct rebuild, or it is refused.
                        let direct = part::rebuild(&full)
                            .map_err(|f| part::describe(&f))?
                            .solid
                            .volume_mm3;
                        let step = rebuild.accepted();
                        if (step.volume_mm3 - direct).abs() > 1e-9 {
                            return Err(format!(
                                "the worker chain reached {} mm³, the part {} mm³",
                                part_edit::number(step.volume_mm3),
                                part_edit::number(direct)
                            ));
                        }
                        let (stride, checkpoints, bytes) = rebuild.stats();
                        Ok(format!(
                            "Part worker · {} features · {count} evaluations · spacing {stride} · {checkpoints} checkpoints · {bytes} retained bytes · {} mm³ · {} references",
                            step.features,
                            part_edit::number(step.volume_mm3),
                            step.faces.len()
                        ))
                    })();
                    (current, report)
                },
                move |w, (current, report)| {
                    let Some(token) = running.borrow_mut().take() else {
                        return;
                    };
                    let report = review::publish(&token, report, || {
                        *chain.borrow_mut() = current;
                    });
                    let status = match report {
                        Ok(s) => s,
                        Err(e) => chain.borrow().as_ref().map_or_else(
                            || e.clone(),
                            |r| {
                                format!(
                                    "{e} · retained part chain · {} features · {} mm³",
                                    r.accepted().features,
                                    part_edit::number(r.accepted().volume_mm3)
                                )
                            },
                        ),
                    };
                    if w.peek(result).is_some() {
                        w.set(page, 0);
                        w.set(result, Arc::from(status));
                    }
                },
            );
        });
    }
    look::button(w, row, "Cancel CAD study", move |_| {
        if let Some(cancel) = running.borrow().as_ref() {
            cancel.cancel();
        }
    });
    const LINES: usize = 5;
    let nav = look::wrap_row(w, body);
    for (label, next) in [("Previous results", false), ("Next results", true)] {
        look::button(w, nav, label, move |w| {
            let pages = w.get(result).lines().count().div_ceil(LINES).max(1);
            let p = w.get(page);
            w.set(
                page,
                if next {
                    (p + 1).min(pages - 1)
                } else {
                    p.saturating_sub(1)
                },
            );
        });
    }
    look::status(w, body, "CAD study", move |w| {
        let report = w.get(result);
        let pages = report.lines().count().div_ceil(LINES).max(1);
        if pages == 1 {
            return report;
        }
        let p = w.get(page).min(pages - 1);
        let lines = report
            .lines()
            .skip(p * LINES)
            .take(LINES)
            .collect::<Vec<_>>()
            .join("\n");
        format!("Results {} / {pages}\n{lines}", p + 1).into()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(entries: &[(&str, Vec<u8>)]) -> Vec<(Text, Value)> {
        entries
            .iter()
            .map(|(k, v)| (Text::from(*k), Value::Bytes(v.clone().into())))
            .collect()
    }

    /// A Dimensioned solid saved before parts existed opens as an editable part that rebuilds to
    /// its bracket's analytic volume; saved as a part, it reopens as that part byte for byte; an
    /// unreadable saved part is kept, never replaced by the bracket; an edit that takes the part
    /// out of the bracket family leaves it without an analytic reference.
    #[test]
    fn a_saved_bracket_opens_as_an_editable_part() {
        let sketch = Sketch {
            fillet: 4.,
            shell: 2.,
            top_scale: 1.1,
            ..DEFAULT
        };
        let solid = serde_json::to_vec(&Solid::build(sketch).expect("the bracket")).unwrap();
        let migrated = opened(&settings(&[("bracket.solid", solid.clone())]));
        // By hand: (3186.2655 − 25π) × ∫₀⁸ f² − (2732.5664 − 25π) × ∫₂⁸ f², f = 1 + z/80.
        assert!(
            migrated
                .note
                .starts_with("Migrated the saved bracket to an editable part · 9446.5111 mm³ part"),
            "{}",
            migrated.note
        );
        assert!(migrated.note.contains("analytic bracket 9446.5111 mm³ · agrees"));
        let history = part::from_json(&migrated.file).expect("the part");
        assert!(bracket_history::bracket_of(&history) == Ok(sketch));
        assert!(migrated.reference.is_some());

        let reopened = opened(&settings(&[
            ("bracket.solid", solid.clone()),
            (PART, migrated.file.clone()),
        ]));
        assert_eq!(reopened.file, migrated.file);
        assert!(reopened.reference.is_some());

        let kept = opened(&settings(&[
            ("bracket.solid", solid),
            (PART, b"{".to_vec()),
        ]));
        assert_eq!(kept.file, b"{".to_vec());
        assert!(kept.reference.is_none());

        let fresh = opened(&[]);
        assert!(fresh.note.starts_with("A new part from the default bracket · 24971.6815 mm³ part"));
        let plain = part::from_json(&fresh.file).expect("the default part");
        let change = part_edit::parse_edit(&plain, "2/depth=48 mm").expect("an edit");
        let deeper = part_edit::preview(&plain, &change).expect("a preview");
        assert!(deeper.acceptable());
        // By hand: (80 × 48 − 25π) × 8 = 30,091.6815 mm³, still a bracket.
        assert!(part_text(&deeper.candidate).starts_with("30091.6815 mm³ part"));
        let second = part_edit::propose(
            &plain,
            &part_edit::Change::Hole {
                face: "top".into(),
                diameter: part::Parameter::typed("4", "mm").unwrap(),
                x: part::Parameter::typed("25", "mm").unwrap(),
                y: part::Parameter::typed("0", "mm").unwrap(),
            },
        )
        .expect("a second hole");
        assert!(part_text(&second).contains("no analytic reference"));
    }
}
