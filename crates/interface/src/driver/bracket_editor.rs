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
use lince_laboratory::bracket::{METHOD, Sketch, Solid, TOL_MM};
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
fn open(w: &mut World, item: ItemId, title: &str, settings: &[(Text, Value)], pid: Pid) {
    let retained = settings.iter().find_map(|(k, v)| match v {
        Value::Bytes(bytes) if &**k == "bracket.solid" => serde_json::from_slice::<Solid>(bytes)
            .ok()
            .filter(|s| s.sketch.validate().is_ok()),
        _ => None,
    });
    let initial = retained.as_ref().map(|s| s.sketch).unwrap_or(DEFAULT);
    let message = retained
        .as_ref()
        .map(describe)
        .unwrap_or_else(|| "Bracket preview · accept to evaluate in a confined worker".into());
    let accepted = Rc::new(RefCell::new(retained));
    let saved = accepted.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            saved
                .borrow()
                .as_ref()
                .and_then(|s| serde_json::to_vec(s).ok())
                .map(|v| vec![("bracket.solid".into(), Value::Bytes(v.into()))])
                .unwrap_or_default()
        }),
    );
    let caption = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            controls(w, item, root, &caption, &message, initial, &accepted, pid);
        }),
    );
}

fn controls(
    w: &mut World,
    item: ItemId,
    root: lince_content::rows::NodeIdx,
    caption: &str,
    message: &str,
    initial: Sketch,
    accepted: &Rc<RefCell<Option<Solid>>>,
    pid: Pid,
) {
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
        kernel_controls(w, body);
        ifc::controls(w, body, pid, accepted);
        let serial = Rc::new(Cell::new(0u64));
        let capture = accepted.clone();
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
                    match result {
                        Ok(solid) => {
                            w.set(status, Arc::from(describe(&solid)));
                            *saved.borrow_mut() = Some(solid);
                        }
                        Err(e) => w.set(status, Arc::from(e)),
                    }
                },
            );
        });
    }
    look::status(w, body, "Solid properties", move |w| w.get(status));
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
fn kernel_controls(w: &mut World, body: lince_content::rows::NodeIdx) {
    use lince_laboratory::bracket::{
        history::{self, Rebuild},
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
