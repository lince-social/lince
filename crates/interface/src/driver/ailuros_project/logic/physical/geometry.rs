//! Select a design signal or source line, an instance, a device or
//! terminal, and its metal. Manual edits stay on the chosen cell source.
use super::*;
use crate::driver::ailuros_project::library::draw::{Canvas, Fit, blank_png};
use chip::{
    geometry::{
        Drawing, Rect, Shape, Tap,
        check::{self, Audit},
    },
    jobs::Step,
    layout::Layout,
    library::{Material, Technology},
};
use lince_content::{
    image::ImageFit,
    rows::{Role, Semantics},
    style::{LayoutStyle, Visual},
};
const SIZE: [u32; 2] = [396, 274];

#[derive(Clone, Copy)]
struct Pick {
    f: forms::Form<9>,
    instance: NodeIdx,
    master: NodeIdx,
    key: NodeIdx,
    focus: NodeIdx,
}
struct Context {
    id: String,
    tech: Technology,
    cell: String,
    key: String,
    path: String,
    selected: Option<gates::Gate>,
}
impl Pick {
    fn context(self, w: &mut World, s: &Session) -> Result<Context, String> {
        let (p, mut c) = library::selected(w, s, self.f)?;
        // The hand editor must still work while its own unsaved corrections
        // invalidate the reviewed master. All other views remain pinned.
        c.views
            .retain(|k| !p.assets.get(k).is_some_and(|a| a.view == View::Geometry));
        let tech = Technology::read(s, &p, &c)?;
        let [mut cell, instance, q, mut key] =
            values(w, [self.master, self.instance, self.f.query, self.key]);
        let selected = if cell.is_empty() {
            // The saved instance identity is useful during edits. Only
            // current route evidence may supply a placement below.
            let r = Key::new(Physical::KIND, &string(w, self.f.id))?.historical::<Mapping>(s)?;
            let plan = &r.data.plan;
            let gate = plan.focus(&q, &instance)?;
            cell = tech.cells.cells[&gate.function].name.clone();
            if plan.library.cells.get(&gate.function) != tech.cells.cells.get(&gate.function) {
                return Err("Remap after the cell library change.".into());
            }
            Some(gate.clone())
        } else {
            None
        };
        if !tech.models.circuits.contains_key(&cell) {
            return Err(format!("No circuit for {cell}."));
        }
        if key.is_empty() {
            key = format!("cell_{cell}")
        }
        let path = View::Geometry.path(&p.id, &key)?;
        Ok(Context {
            id: p.id,
            tech,
            cell,
            key,
            path,
            selected,
        })
    }
    fn drawing(self, w: &mut World, s: &Session) -> Result<(Context, Drawing), String> {
        let c = self.context(w, s)?;
        let d = Drawing::read(s, &c.path)?;
        if d.cell != c.cell {
            return Err(format!(
                "{} contains {}, expected {}.",
                c.path, d.cell, c.cell
            ));
        }
        Ok((c, d))
    }
}
fn render(c: &Context, d: &Drawing, a: &Audit, query: &str) -> Arc<[u8]> {
    let mut canvas = Canvas::new(SIZE);
    let cell = &c.tech.models.circuits[&c.cell];
    let hi = [cell.width_nm as i64, cell.height_nm as i64];
    let fit = Fit::new([0, 0], hi, [366., 244.], [198, 137], true);
    canvas.rect(fit.at([0, 0]), fit.at(hi), [152, 159, 174, 255], false);
    let focus = a.highlight(d, &c.tech, query).unwrap_or_default();
    let at = |p: [u32; 2]| fit.at(p.map(i64::from));
    for cuts in [false, true] {
        for (id, shape) in &d.shapes {
            let layer = c.tech.stack.layers.get(&shape.layer);
            let cut = layer.is_some_and(|v| matches!(v.material, Material::Cut { .. }));
            if cut != cuts {
                continue;
            }
            let shade = match layer.map(|v| v.number % 3) {
                Some(0) => [77, 178, 206, 255],
                Some(1) => [159, 122, 207, 255],
                _ => [88, 173, 138, 255],
            };
            let shade = if cut { [243, 177, 90, 255] } else { shade };
            let tint = if focus.contains(id) {
                shade
            } else {
                [70, 77, 90, 255]
            };
            let [lo, hi] = [at(shape.rect.lo), at(shape.rect.hi)];
            canvas.rect(lo, hi, tint, true);
            if query == id {
                canvas.rect(lo, hi, [255, 255, 255, 255], false)
            }
        }
    }
    for (id, tap) in &d.terminals {
        let selected = id == query || id.split_once('.').is_some_and(|(name, _)| name == query);
        canvas.disc(
            at(tap.xy),
            if selected { 4 } else { 2 },
            if selected {
                [255, 222, 83, 255]
            } else {
                [244, 245, 246, 255]
            },
            true,
        );
    }
    for f in &a.findings {
        canvas.cross(at(f.at), [255, 65, 82, 255])
    }
    canvas.done()
}
fn picture(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, pick: Pick) {
    let image = w.image_from_bytes(Arc::<[u8]>::from(blank_png(SIZE)));
    let node = w.image(
        panel,
        LayoutStyle::default().fixed(SIZE[0] as f32, SIZE[1] as f32),
        Visual::NONE,
        image,
        ImageFit::Fill,
    );
    w.semantics(
        node,
        Semantics {
            role: Role::Image,
            name: Some("Selected cell conductors, cuts and terminals".into()),
            ..Default::default()
        },
    );
    let v = v.clone();
    w.effect(move |w| {
        let pixels = v
            .shared(w)
            .and_then(|shared| {
                let _ = w.get(shared.turn);
                let (c, d) = pick.drawing(w, &shared.session.borrow()).ok()?;
                let a = check::inspect(&d, &c.tech).ok()?;
                Some(render(&c, &d, &a, &string(w, pick.focus)))
            })
            .unwrap_or_else(|| Canvas::new(SIZE).done());
        w.set_image_pixels(image, SIZE, pixels)
    });
}
fn detail(s: &Session, w: &mut World, pick: Pick) -> Result<String, String> {
    let (c, d) = pick.drawing(w, s)?;
    let a = check::inspect(&d, &c.tech)?;
    let query = string(w, pick.focus);
    let chosen = a.highlight(&d, &c.tech, &query)?;
    let cell = d.circuit(&c.tech)?;
    let mut rows = vec![format!(
        "{} · {} × {} nm · {}",
        d.cell, cell.width_nm, cell.height_nm, c.path
    )];
    let mut placement = None;
    if let Some(g) = &c.selected {
        rows.push(format!(
            "{} L{} {} → {} → {} · {}",
            g.origin.source, g.origin.operation, g.origin.signal, g.name, g.to, c.cell
        ));
        let id = string(w, pick.f.id);
        let placed = (|| -> Result<_, String> {
            let (process, selection) = library::selected(w, s, pick.f)?;
            let matches_route = process.selected(&selection)?.iter().any(|key| {
                let asset = &process.assets[key];
                asset.view == View::Geometry && asset.member == c.path
            });
            if !matches_route {
                return Err("This drawing is outside the routed master's selected views.".into());
            }
            let record = jobs::prepare(s, &id, Step::Route)?.review(s)?;
            let (_, _, r) = report(s, pick.f, w)?;
            let path = chip::product(&id, "layout", "route.def")?;
            let layout = Layout::read(&members::text_in(s, &path)?, &c.tech, &r.data.plan)?;
            rows.push(format!(
                "{} · {}",
                record.outcome.describe(),
                layout.describe(g, &c.tech)?
            ));
            Ok(layout.components[&g.name].clone())
        })();
        match placed {
            Ok(part) => placement = Some(part),
            Err(e) => rows.push(format!("Local coordinates only · {e}")),
        }
    }
    let nodes = cell.terminals(&c.tech.kit);
    let selected = chosen
        .iter()
        .filter_map(|id| a.component.get(id))
        .collect::<BTreeSet<_>>();
    for (pin, group) in &a.bindings {
        if selected.contains(group) {
            let tap = &d.terminals[pin];
            rows.push(format!(
                "{pin} · {} · {} at {:?} nm · group {group}",
                nodes[pin], tap.layer, tap.xy
            ));
        }
    }
    for id in chosen.iter().take(64) {
        let shape = &d.shapes[id];
        let die = placement
            .as_ref()
            .map(|part| part.transform([cell.width_nm, cell.height_nm], shape.rect))
            .transpose()?;
        let xy = die
            .map(|r| format!(" · die {:?} to {:?}", r.lo, r.hi))
            .unwrap_or_default();
        let local = chip::layout::wiring::Element::read(shape, &c.tech)?;
        rows.push(format!(
            "{id} · {}{xy} · local sheet estimate",
            local.describe()
        ));
    }
    if cell.behavior == chip::models::Behavior::Inverter && a.findings.is_empty() {
        for point in &c.tech.operating {
            let step = chip::verification::inverter(&c.tech, &d, point, 1.)?;
            rows.push(format!(
                "{} · 1 fF step · before extraction {:.3} ps · after {:.3} ps",
                point.corner, step.before_ps, step.after_ps
            ))
        }
    }
    Ok(rows.join("\n"))
}

fn edit_controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, pick: Pick) {
    let [name, layer, position] = fields(
        w,
        panel,
        [
            ("Object", "contact0", 145.),
            ("Layer", "V23", 125.),
            ("Corners or point in nm", "10 10 50 50", 205.),
        ],
    );
    let row = look::wrap_row(w, panel);
    let view = v.clone();
    look::button(w, row, "Load selected object", move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open a project.");
        };
        let fields = (|| -> Result<_, String> {
            let (_, d) = pick.drawing(w, &shared.session.borrow())?;
            let id = string(w, pick.focus);
            if let Some(a) = d.shapes.get(&id) {
                let [x, y] = a.rect.lo;
                let [r, t] = a.rect.hi;
                Ok([id, a.layer.clone(), format!("{x} {y} {r} {t}")])
            } else if let Some(tap) = d.terminals.get(&id) {
                let [x, y] = tap.xy;
                Ok([id, tap.layer.clone(), format!("{x} {y}")])
            } else {
                Err("Select one terminal or shape by name.".into())
            }
        })();
        match fields {
            Ok(values) => {
                for (field, value) in [name, layer, position].into_iter().zip(values) {
                    w.set_field_text(field, &value);
                }
            }
            Err(e) => view.say(w, e),
        }
    });
    for (mode, label) in [
        (0, "Set rectangle"),
        (1, "Set terminal"),
        (2, "Remove object"),
    ] {
        action(w, row, v, label, move |w, s| {
            let (c, mut d) = pick.drawing(w, s)?;
            let [id, layer, location] = values(w, [name, layer, position]);
            let numbers = || {
                location
                    .split_whitespace()
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| "Use integer coordinates in nm.")
                    })
                    .collect::<Result<Vec<_>, _>>()
            };
            match mode {
                0 => {
                    if !c.tech.stack.layers.contains_key(&layer)
                        || d.circuit(&c.tech)?.terminals(&c.tech.kit).contains_key(&id)
                    {
                        return Err("Choose a declared layer and a separate shape name.".into());
                    }
                    let [x, y, r, t] = numbers()?
                        .try_into()
                        .map_err(|_| "Enter left bottom right top.")?;
                    d.shapes.insert(
                        id.clone(),
                        Shape {
                            layer,
                            rect: Rect {
                                lo: [x, y],
                                hi: [r, t],
                            },
                        },
                    );
                }
                1 => {
                    if !d.circuit(&c.tech)?.terminals(&c.tech.kit).contains_key(&id)
                        || !c.tech.stack.conductor(&layer)
                        || d.shapes.contains_key(&id)
                    {
                        return Err(
                            "Choose a circuit pin or device.G, .S, .D, .B and a conductor.".into(),
                        );
                    }
                    let xy = numbers()?.try_into().map_err(|_| "Enter x y.")?;
                    d.terminals.insert(id.clone(), Tap { layer, xy });
                }
                _ => {
                    if d.shapes.remove(&id).is_none() && d.terminals.remove(&id).is_none() {
                        return Err(format!("Missing {id}."));
                    }
                }
            }
            d.save(s, &c.id, &c.key)?;
            w.set_field_text(pick.focus, if mode == 2 { "all" } else { &id });
            Ok(format!(
                "{label} · {}. Check the cell, then rebind the reviewed geometry.",
                c.path
            ))
        });
    }
}
pub(super) fn controls(w: &mut World, panel: NodeIdx, v: &Rc<Castle>, f: forms::Form<9>) {
    section(
        w,
        panel,
        v,
        "Gate, contacts and cell editing",
        move |w, panel, v| {
            caption(
                w,
                panel,
                "Use the Physical design query for a signal, line, instance or critical path. Choose a gate below. For a separate cell exercise, enter its master name instead. All dimensions use nm.",
            );
            let [instance, master, key, focus] = fields(
                w,
                panel,
                [
                    ("Instance in query", "", 135.),
                    ("Manual master", "", 135.),
                    ("Geometry key", "", 145.),
                    ("Pin, device, shape or x,y", "all", 220.),
                ],
            );
            let pick = Pick {
                f,
                instance,
                master,
                key,
                focus,
            };
            show(w, panel, v, "Select an instance", move |w, s| {
                let (_, _, r) = report(s, f, w)?;
                let q = string(w, f.query);
                let gates = r.data.plan.instances(&q)?;
                Ok(gates
                    .into_iter()
                    .map(|g| format!("{} · {} → {}", g.name, g.from.join(", "), g.to))
                    .collect::<Vec<_>>()
                    .join("\n"))
            });
            let row = look::wrap_row(w, panel);
            let view = v.clone();
            look::button(w, row, "Next gate", move |w| {
                let Some(shared) = view.shared(w) else {
                    return view.say(w, "Open a project.");
                };
                let next = (|| -> Result<_, String> {
                    let (_, _, r) = report(&shared.session.borrow(), f, w)?;
                    let list = r.data.plan.instances(&string(w, f.query))?;
                    let current = string(w, instance);
                    let i = list
                        .iter()
                        .position(|g| g.name == current)
                        .map_or(0, |i| (i + 1) % list.len());
                    Ok(list[i].name.clone())
                })();
                match next {
                    Ok(id) => {
                        w.set_field_text(master, "");
                        w.set_field_text(instance, &id);
                    }
                    Err(e) => view.say(w, e),
                }
            });
            for (exercise, label) in [(true, "New contact exercise"), (false, "New empty master")] {
                action(w, row, v, label, move |w, s| {
                    let c = pick.context(w, s)?;
                    if s.bytes_of(&c.path).is_some() {
                        return Err("Choose a fresh geometry key to preserve this master.".into());
                    }
                    let drawing = if exercise {
                        Drawing::exercise(&c.tech, &c.cell)?
                    } else {
                        Drawing::blank(&c.cell)
                    };
                    drawing.save(s, &c.id, &c.key)?;
                    Ok(format!(
                        "Created {}. Use its geometry key {} in Process library.",
                        c.path, c.key
                    ))
                });
            }
            let view = v.clone();
            look::button(w, row, "Open cell source", move |w| {
                let Some(shared) = view.shared(w) else {
                    return view.say(w, "Open a project.");
                };
                let result = pick.drawing(w, &shared.session.borrow());
                match result {
                    Ok((c, _)) => editor::open(w, &view, &c.path, ""),
                    Err(e) => view.say(w, e),
                }
            });
            show(w, panel, v, "Circuit and geometry key", move |w, s| {
                let c = pick.context(w, s)?;
                let cell = &c.tech.models.circuits[&c.cell];
                Ok(format!(
                    "{} · {}\n{}",
                    c.key,
                    c.path,
                    cell.describe(&c.tech.kit, "all")?
                ))
            });
            caption(
                w,
                panel,
                "Selection uses the saved map while editing. The contact exercise connects terminals on two test layers. It demonstrates opens and shorts and does not establish a foundry cell. Colored metal marks the selection, gold marks cuts, dots are terminals and red crosses locate findings.",
            );
            picture(w, panel, v, pick);
            edit_controls(w, panel, v, pick);
            show(
                w,
                panel,
                v,
                "Device contacts and conductor geometry",
                move |w, s| detail(s, w, pick),
            );
            show(w, panel, v, "Cell checks", move |w, s| {
                let (c, d) = pick.drawing(w, s)?;
                Ok(check::inspect(&d, &c.tech)?.describe())
            });
        },
    );
}
