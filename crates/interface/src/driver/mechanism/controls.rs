use super::*;
use lince_controls::dropdown::{self, DropdownDef};

fn triple(p: Point) -> String {
    format!("{}, {}, {}", p[0], p[1], p[2])
}

fn numbers<const N: usize>(w: &World, field: NodeIdx, name: &str) -> Result<[f64; N], String> {
    let text = look::field_text(w, field);
    let error = || format!("Enter {N} finite values separated by commas for {name}.");
    let mut values = text.split(',');
    let mut result = [0.; N];
    for value in &mut result {
        *value = values
            .next()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite())
            .ok_or_else(error)?;
    }
    if values.next().is_some() {
        return Err(error());
    }
    Ok(result)
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Form {
    Body(u32),
    Joint(u32),
    Gravity,
    Model,
}

#[derive(Default)]
pub(super) struct Drafts(RefCell<std::collections::BTreeMap<Form, Rc<Draft>>>);

impl Drafts {
    fn form(&self, key: Form) -> Rc<Draft> {
        self.0.borrow_mut().entry(key).or_default().clone()
    }

    pub(super) fn reconcile(&self, old: &Definition, next: &Definition) {
        self.0.borrow_mut().retain(|form, draft| match *form {
            Form::Body(id) => old
                .bodies
                .iter()
                .find(|b| b.id == id)
                .is_some_and(|b| next.bodies.contains(b)),
            Form::Joint(id) => {
                let unchanged = id == 0
                    || old
                        .joints
                        .iter()
                        .find(|j| j.id == id)
                        .is_some_and(|j| next.joints.contains(j));
                unchanged
                    && draft.ends.get().is_none_or(|ends| {
                        ends.iter()
                            .all(|id| next.bodies.iter().any(|b| b.id == *id))
                    })
            }
            Form::Gravity => old.gravity_m_s2 == next.gravity_m_s2,
            Form::Model => old.name == next.name,
        });
    }
}

#[derive(Default)]
struct Draft {
    text: RefCell<std::collections::BTreeMap<&'static str, Arc<str>>>,
    toggle: Cell<Option<bool>>,
    ends: Cell<Option<[u32; 2]>>,
    kind: Cell<Option<JointKind>>,
}

impl Draft {
    fn field(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        name: &'static str,
        text: &str,
    ) -> NodeIdx {
        let initial = self.text.borrow().get(name).cloned();
        let field = look::field(w, parent, name, initial.as_deref().unwrap_or(text), 128);
        let draft = self.clone();
        let saved = text.to_owned();
        w.effect(move |w| {
            if let Some((value, _)) = w.field_value(field) {
                if value.as_ref() == saved {
                    draft.text.borrow_mut().remove(name);
                } else {
                    draft.text.borrow_mut().insert(name, value);
                }
            }
        });
        field
    }

    fn toggle(self: &Rc<Self>, w: &mut World, initial: bool) -> Signal<bool> {
        let signal = w.signal(self.toggle.get().unwrap_or(initial));
        let draft = self.clone();
        w.effect(move |w| draft.toggle.set(Some(w.get(signal))));
        signal
    }
}

fn hint(w: &mut World, parent: NodeIdx, text: &str) {
    look::paragraph(w, parent, look::SMALL, look::MUTED, text);
}

fn button_group(w: &mut World, parent: NodeIdx, caption: &str) -> NodeIdx {
    look::section_heading(w, parent, caption);
    look::wrap_row(w, parent)
}

fn choose(
    w: &mut World,
    parent: NodeIdx,
    name: &'static str,
    options: Vec<(u32, Arc<str>)>,
    signal: Signal<Option<u32>>,
) {
    let options = Rc::new(options);
    let (labels, ids) = (options.clone(), options.clone());
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: name,
        },
        move |_| labels.iter().map(|(_, name)| name.clone()).collect(),
        move |w| {
            let selected = w.get(signal);
            ids.iter().position(|(id, _)| Some(*id) == selected)
        },
        move |w, i| {
            if let Some((id, _)) = options.get(i) {
                w.set(signal, Some(*id));
            }
        },
    );
}

fn names(m: &Definition) -> Vec<(u32, Arc<str>)> {
    m.bodies
        .iter()
        .map(|b| {
            (
                b.id,
                format!(
                    "#{} · {}{}",
                    b.id,
                    b.name,
                    if b.fixed { " · fixed" } else { "" }
                )
                .into(),
            )
        })
        .collect()
}

fn next_id(ids: impl Iterator<Item = u32>) -> Result<u32, String> {
    ids.max()
        .unwrap_or_default()
        .checked_add(1)
        .ok_or_else(|| "No IDs left.".into())
}

impl Editor {
    fn link(&self, w: &mut World, from: Option<u32>) -> Result<(), String> {
        let mut id = 0;
        self.edit(w, |m| {
            id = m.append_link(from)?;
            Ok(())
        })?;
        w.set(self.selected, Some(id));
        if from.is_some() {
            w.set(self.joint, self.current(w).joints.last().map(|j| j.id));
        }
        Ok(())
    }

    pub(super) fn motion(
        self: &Rc<Self>,
        w: &mut World,
        root: NodeIdx,
        m: &Definition,
        selected: Option<u32>,
    ) {
        let row = button_group(w, root, "Build a mechanism");
        if m.bodies.is_empty() {
            let support = self.button(w, row, "Add support", |e, w| e.link(w, None));
            look::bind_action_style(w, support, look::ActionStyle::Primary, |_| false);
            let page = self.page;
            look::button(w, row, "New body", move |w| w.set(page, Page::Bodies));
            hint(
                w,
                root,
                "Start with a fixed support. Add a hinged link for each moving part, then push the last link and press Play.",
            );
        } else {
            self.button(w, row, "Add hinged link", move |e, w| e.link(w, selected));
            let page = self.page;
            look::button(w, row, "Edit body", move |w| w.set(page, Page::Bodies));
            choose(w, root, "Active body", names(m), self.selected);
            let impulse = self.drafts.form(Form::Body(selected.unwrap_or(0))).field(
                w,
                root,
                "Push in X, Y, Z (N·s)",
                "0.03, 0, 0",
            );
            self.button(w, root, "Apply push", move |e, w| {
                let id = selected.ok_or("Choose a body.")?;
                let p = numbers(w, impulse, "push")?;
                e.push(w, id, p, None)?;
                let playing = w.peek(e.running) == Some(true);
                e.say(
                    w,
                    if playing {
                        "Push applied."
                    } else {
                        "Push applied. Press Play or Step."
                    },
                );
                Ok(())
            });
            hint(
                w,
                root,
                "Drag a movable body to pull it, then release it. You can also type a push above.",
            );
            if m.joints.iter().any(|j| j.motor.is_some()) {
                let power = self.power;
                look::toggle_button(
                    w,
                    root,
                    power,
                    "Motor supply",
                    "Supply off · 0 V",
                    "Supply on",
                );
                hint(
                    w,
                    root,
                    "At 0 V the winding can still brake a moving shaft.",
                );
            }
        }
        look::section_heading(w, root, "Environment");
        let gravity = self.drafts.form(Form::Gravity).field(
            w,
            root,
            "Gravity in X, Y, Z (m/s²)",
            &triple(m.gravity_m_s2),
        );
        self.button(w, root, "Apply gravity", move |e, w| {
            let value = numbers(w, gravity, "gravity")?;
            e.edit(w, |m| {
                m.gravity_m_s2 = value;
                Ok(())
            })
        });
        hint(
            w,
            root,
            "The view shows Y upwards. Each edit resets motion. Each step advances 5 ms.",
        );
    }

    pub(super) fn bodies(
        self: &Rc<Self>,
        w: &mut World,
        root: NodeIdx,
        m: &Definition,
        selected: Option<u32>,
    ) {
        let row = button_group(w, root, "Bodies");
        self.button(w, row, "Add body", |e, w| {
            let mut id = 0;
            e.edit(w, |m| {
                id = next_id(m.bodies.iter().map(|b| b.id))?;
                let x = m
                    .bodies
                    .last()
                    .map_or(0., |b| b.centre_m[0] + b.size_m[0] * 0.5 + 0.1);
                m.bodies.push(Body::block(id, [x, 0., 0.], [0.1; 3]));
                Ok(())
            })?;
            w.set(e.selected, Some(id));
            Ok(())
        });
        let copy = self.button(w, row, "Copy selection", |e, w| e.from_selection(w));
        w.rows.handlers.entry(copy).or_default().keep_selection = true;
        hint(
            w,
            root,
            "Copy selection takes the size of each selected workspace item at 1 mm per unit and places separate 5 cm deep boxes in a row. Originals stay unchanged.",
        );
        let Some(body) = m.bodies.iter().find(|b| Some(b.id) == selected).cloned() else {
            return;
        };
        choose(w, root, "Active body", names(m), self.selected);
        let id = body.id;
        let draft = self.drafts.form(Form::Body(id));
        let name = draft.field(w, root, "Body name", &body.name);
        let at = draft.field(w, root, "Centre X, Y, Z (m)", &triple(body.centre_m));
        let size = draft.field(w, root, "Width, height, depth (m)", &triple(body.size_m));
        let density = draft.field(w, root, "Density (kg/m³)", &body.density_kg_m3.to_string());
        let surface = draft.field(
            w,
            root,
            "Friction, restitution",
            &format!("{}, {}", body.friction, body.restitution),
        );
        let force = draft.field(w, root, "Constant force X, Y, Z (N)", &triple(body.force_n));
        let fixed = draft.toggle(w, body.fixed);
        look::toggle_button(w, root, fixed, "Body motion", "Movable", "Fixed");
        let attached: Vec<_> = m
            .joints
            .iter()
            .filter(|j| j.bodies.contains(&id))
            .map(|j| format!("#{}", j.id))
            .collect();
        if !attached.is_empty() {
            hint(
                w,
                root,
                &format!(
                    "Attached joints {} · Remove them before deleting this body.",
                    attached.join(", ")
                ),
            );
        }
        let row = look::wrap_row(w, root);
        let apply = self.button(w, row, "Apply body", move |e, w| {
            let [friction, restitution] = numbers(w, surface, "friction and restitution")?;
            let replacement = Body {
                id,
                name: look::field_text(w, name),
                centre_m: numbers(w, at, "centre")?,
                size_m: numbers(w, size, "size")?,
                density_kg_m3: numbers::<1>(w, density, "density")?[0],
                fixed: w.peek(fixed).unwrap_or(false),
                force_n: numbers(w, force, "constant force")?,
                friction,
                restitution,
            };
            e.edit(w, |m| {
                *m.bodies
                    .iter_mut()
                    .find(|b| b.id == id)
                    .ok_or("Body changed.")? = replacement;
                Ok(())
            })
        });
        look::bind_action_style(w, apply, look::ActionStyle::Primary, |_| false);
        self.button(w, row, "Duplicate body", move |e, w| {
            let mut copy = body.clone();
            copy.id = next_id(e.current(w).bodies.iter().map(|b| b.id))?;
            copy.centre_m[0] += copy.size_m[0] * 1.2;
            let id = copy.id;
            e.edit(w, |m| {
                m.bodies.push(copy);
                Ok(())
            })?;
            w.set(e.selected, Some(id));
            Ok(())
        });
        let remove = self.button(w, row, "Delete body", move |e, w| {
            e.edit(w, |m| {
                m.bodies.retain(|b| b.id != id);
                Ok(())
            })
        });
        look::bind_action_style(w, remove, look::ActionStyle::Destructive, move |_| {
            !attached.is_empty()
        });
    }

    fn from_selection(&self, w: &mut World) -> Result<(), String> {
        let placing = w
            .ext::<store::Placing>()
            .ok_or("Workspace selection unavailable.")?;
        let selection = w
            .peek(placing.workspace.model().selection)
            .unwrap_or_default();
        let parts: Vec<_> = selection
            .into_iter()
            .filter(|&i| i != self.item && !w.is_inert(i))
            .filter_map(|id| w.items.get(&id).map(|i| (i.title.to_string(), i.size)))
            .collect();
        if parts.is_empty() {
            return Err("Select one or more workspace items first.".into());
        }
        self.edit(w, |m| {
            let mut edge = m
                .bodies
                .iter()
                .map(|b| b.centre_m[0] + b.size_m[0] / 2.)
                .fold(0., f64::max);
            for (name, [width, height]) in parts {
                let id = next_id(m.bodies.iter().map(|b| b.id))?;
                let size = [f64::from(width) * 0.001, f64::from(height) * 0.001, 0.05];
                edge += 0.02;
                let mut b = Body::block(id, [edge + size[0] / 2., 0., 0.], size);
                if !name.trim().is_empty() {
                    b.name = name;
                }
                edge += size[0];
                m.bodies.push(b);
            }
            Ok(())
        })
    }

    pub(super) fn joints(
        self: &Rc<Self>,
        w: &mut World,
        root: NodeIdx,
        m: &Definition,
        selected: Option<u32>,
    ) {
        let row = button_group(w, root, "Connections");
        if m.bodies.len() < 2 {
            hint(w, root, "Add two bodies or extend the support on Motion.");
            return;
        }
        self.button(w, row, "New joint", |e, w| {
            w.set(e.joint, None);
            Ok(())
        });
        if !m.joints.is_empty() {
            let opts = m
                .joints
                .iter()
                .map(|j| {
                    (
                        j.id,
                        format!(
                            "#{} · {} · {} → {}",
                            j.id,
                            j.kind.name(),
                            j.bodies[0],
                            j.bodies[1]
                        )
                        .into(),
                    )
                })
                .collect();
            choose(w, root, "Active joint", opts, self.joint);
        }
        let new = Joint {
            id: 0,
            bodies: [m.bodies[0].id, m.bodies[1].id],
            kind: JointKind::Revolute,
            axis: [0., 0., 1.],
            pivot_m: std::array::from_fn(|k| {
                (m.bodies[0].centre_m[k] + m.bodies[1].centre_m[k]) / 2.
            }),
            limits: None,
            motor: None,
        };
        let j = m
            .joints
            .iter()
            .find(|j| Some(j.id) == selected)
            .unwrap_or(&new);
        let draft = self.drafts.form(Form::Joint(j.id));
        let [a, b] = draft
            .ends
            .get()
            .unwrap_or(j.bodies)
            .map(|id| w.signal(Some(id)));
        let pair = look::wrap_row(w, root);
        for (label, sig) in [("First body", a), ("Second body", b)] {
            let column = look::form_column(w, pair, 160.);
            look::label(w, column, look::SMALL, look::MUTED, label);
            choose(w, column, label, names(m), sig);
        }
        use JointKind::*;
        let kinds = [Fixed, Revolute, Prismatic, Cylindrical, Planar, Spherical];
        let kind = w.signal(draft.kind.get().unwrap_or(j.kind));
        let options = draft.clone();
        w.effect(move |w| {
            options.kind.set(Some(w.get(kind)));
            options
                .ends
                .set(Some([a, b].map(|id| w.get(id).unwrap_or(0))));
        });
        look::label(w, root, look::SMALL, look::MUTED, "Joint type");
        dropdown::dropdown(
            w,
            root,
            DropdownDef {
                name: "Joint type",
                placeholder: "Joint type",
            },
            move |_| kinds.iter().map(|k| Arc::from(k.name())).collect(),
            move |w| {
                let selected = w.get(kind);
                kinds.iter().position(|k| *k == selected)
            },
            move |w, i| {
                if let Some(k) = kinds.get(i) {
                    w.set(kind, *k)
                }
            },
        );
        let pivot = draft.field(w, root, "Pivot X, Y, Z (m)", &triple(j.pivot_m));
        let axis = draft.field(w, root, "Axis X, Y, Z", &triple(j.axis));
        let limits = draft.field(
            w,
            root,
            "Lower, upper limits",
            &j.limits
                .map(|[a, b]| format!("{a}, {b}"))
                .unwrap_or_default(),
        );
        hint(
            w,
            root,
            "Use metres for slides and cylindrical travel, radians for angles. Leave blank for unrestricted travel. Fixed joints have no travel.",
        );
        let motor = draft.toggle(w, j.motor.is_some());
        look::toggle_button(
            w,
            root,
            motor,
            "Shaft drive",
            "Attach DC motor",
            "DC motor attached",
        );
        let d = j.motor.unwrap_or_default();
        let fields = Rc::new(Cell::new(None));
        let inputs = fields.clone();
        w.effect(move |w| {
            if w.get(motor) {
                w.untrack(|w| {
                    let panel = look::stack(w,root);
                    inputs.set(Some([
                        draft.field(w,panel,"Supply (V)",&d.volts.to_string()),
                        draft.field(w,panel,"Loop, winding (Ω)",&format!("{}, {}",d.loop_ohms,d.winding_ohms)),
                        draft.field(w,panel,"Motor constant (N·m/A)",&d.nm_a.to_string()),
                        draft.field(w,panel,"Capacity (J/K), cooling (W/K), ambient (K)",&triple([d.heat_capacity_j_k,d.cooling_w_k,d.ambient_k])),
                    ]));
                    hint(w,panel,"Revolute only. DC winding with back-EMF, no inductance. Winding losses heat one uniform mass. Resistance stays constant.");
                });
            } else { inputs.set(None); }
        });
        let row = look::wrap_row(w, root);
        let id = j.id;
        let save = self.button(
            w,
            row,
            if id == 0 { "Add joint" } else { "Apply joint" },
            move |e, w| {
                let drive = if let Some([v, r, k, t]) = fields.get() {
                    let [loop_ohms, winding_ohms] = numbers(w, r, "resistance")?;
                    let [heat_capacity_j_k, cooling_w_k, ambient_k] =
                        numbers(w, t, "thermal properties")?;
                    Some(Motor {
                        volts: numbers::<1>(w, v, "voltage")?[0],
                        loop_ohms,
                        winding_ohms,
                        nm_a: numbers::<1>(w, k, "motor constant")?[0],
                        heat_capacity_j_k,
                        cooling_w_k,
                        ambient_k,
                    })
                } else {
                    None
                };
                let mut joint = Joint {
                    id,
                    bodies: [a, b].map(|s| w.peek(s).flatten().unwrap_or(0)),
                    kind: w.peek(kind).ok_or("Choose a joint type.")?,
                    pivot_m: numbers(w, pivot, "pivot")?,
                    axis: numbers(w, axis, "axis")?,
                    limits: if look::field_text(w, limits).is_empty() {
                        None
                    } else {
                        Some(numbers(w, limits, "limits")?)
                    },
                    motor: drive,
                };
                if id == 0 {
                    joint.id = next_id(e.current(w).joints.iter().map(|j| j.id))?;
                }
                let chosen = joint.id;
                e.edit(w, |m| {
                    if id == 0 {
                        m.joints.push(joint);
                    } else {
                        *m.joints
                            .iter_mut()
                            .find(|j| j.id == id)
                            .ok_or("Joint changed.")? = joint;
                    }
                    Ok(())
                })?;
                e.drafts.0.borrow_mut().remove(&Form::Joint(id));
                w.set(e.joint, Some(chosen));
                Ok(())
            },
        );
        look::bind_action_style(w, save, look::ActionStyle::Primary, |_| false);
        if id != 0 {
            let remove = self.button(w, row, "Delete joint", move |e, w| {
                e.edit(w, |m| {
                    m.joints.retain(|j| j.id != id);
                    Ok(())
                })
            });
            look::bind_action_style(w, remove, look::ActionStyle::Destructive, |_| false);
        }
    }

    pub(super) fn portable(self: &Rc<Self>, w: &mut World, root: NodeIdx, m: &Definition) {
        look::section_heading(w, root, "Definition");
        let name = self
            .drafts
            .form(Form::Model)
            .field(w, root, "Model name", &m.name);
        self.button(w, root, "Rename model", move |e, w| {
            let name = look::field_text(w, name);
            e.edit(w, |m| {
                m.name = name;
                Ok(())
            })
        });
        let row = button_group(w, root, "Reuse this revision");
        self.button(w, row, "Place copy", |e, w| place(w, e.item, &e.current(w)));
        self.button(w, row, "Copy JSON", |e, w| {
            let text = e.current(w).encode()?;
            w.copy_text(&text);
            e.say(w, "Copied the model definition.");
            Ok(())
        });
        hint(
            w,
            root,
            "Copies start at rest with independent settings. Save as Custom Castle to keep a named entry in the library.",
        );
        let json = look::field(
            w,
            root,
            "Mechanism JSON",
            &self.import.borrow(),
            lince_laboratory::mechanism::MAX_BYTES + 1,
        );
        let e = self.clone();
        w.effect(move |w| {
            if let Some((text, _)) = w.field_value(json) {
                *e.import.borrow_mut() = text;
            }
        });
        self.button(w, root, "Import model", move |e, w| {
            let data = Definition::parse(&look::field_text(w, json))?;
            e.install(w, data)?;
            e.drafts.0.borrow_mut().clear();
            e.say(
                w,
                "Loaded the definition at rest. Undo restores the previous model.",
            );
            Ok(())
        });
        hint(
            w,
            root,
            "Import replaces this definition after validation. Models use metres, kilograms, seconds and axis-aligned boxes at rest. Motion and inputs are temporary.",
        );
    }
}
