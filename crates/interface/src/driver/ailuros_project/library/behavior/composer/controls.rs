use super::*;

pub(crate) fn show(
    w: &mut World,
    parent: NodeIdx,
    v: &Rc<Castle>,
    map: NodeIdx,
    evaluator: NodeIdx,
) {
    records::section(w, parent, v, "Compose behavior", move |w, p, v| {
        let identity = fields(
            w,
            p,
            [
                ("Graph name", "contact", 150.),
                ("Graph revision", "1", 88.),
            ],
        );
        let row = look::wrap_row(w, p);
        action(w, row, v, "New graph", move |w, _, s| {
            let [id, rev] = values(w, identity);
            let lib = &s.work.library;
            let ports = component(lib)?
                .variant_ports(&string(w, map))?
                .into_iter()
                .map(|(_, name)| name)
                .collect();
            let draft = Draft::new(&id, &rev, ports, &string(w, evaluator))?;
            lib.composer.borrow_mut().replace(draft);
            Ok(format!(
                "{id} revision {rev} · choose two terminals and an element."
            ))
        });
        action(w, row, v, "Edit current behavior", move |w, _, s| {
            let lib = &s.work.library;
            let selected = lib.model.borrow();
            let a = selected
                .as_ref()
                .ok_or("Choose an existing behavior first.")?;
            let graph = Draft::read(&a.bytes)?;
            let d = &a.definition;
            w.set_field_text(identity[0], &d.id);
            w.set_field_text(identity[1], &d.revision);
            w.set_field_text(evaluator, &d.evaluator);
            if let Some(link) = component(lib)?.model {
                w.set_field_text(map, &link.map_text());
            }
            let mut editor = lib.composer.borrow_mut();
            editor.replace(graph);
            editor.linked = Some(sha256_hex(&a.bytes));
            Ok(
                "Drawing the selected behavior. Give changes a new revision before publishing."
                    .into(),
            )
        });
        action(w, row, v, "Set graph revision", move |w, _, s| {
            let [id, rev] = values(w, identity);
            let mut editor = s.work.library.composer.borrow_mut();
            let draft = editor.graph()?.revision(&id, &rev)?;
            editor.replace(draft);
            Ok(format!("Editing {id} revision {rev}"))
        });
        for (label, reverse) in [("Undo graph edit", false), ("Redo graph edit", true)] {
            action(w, row, v, label, move |_, _, s| {
                s.work.library.composer.borrow_mut().history(reverse)
            });
        }
        show_value(w, p, v, "Behavior drawing", |e| {
            let d = e.graph()?.definition()?;
            Ok(format!(
                "{} revision {} · {} · ports {} · {} elements · {}",
                d.id,
                d.revision,
                d.evaluator,
                d.ports.join(", "),
                d.elements.len(),
                if e.pending() { "pending" } else { "linked" }
            ))
        });
        records::section(w, p, v, "Parameters and controls", inputs);
        records::section(w, p, v, "Transfer curves", curves);
        wiring(w, p, v);
        let limits = fields(w, p, [
            ("Limit name", "coverage", 118.),
            ("Limit description", "", 238.),
        ]);
        let row = look::wrap_row(w, p);
        action(w, row, v, "Describe limit", move |w, _, s| {
            let [key, statement] = values(w, limits);
            s.work.library.composer.borrow_mut().edit(Edit::Limit { key, statement })
        });
        show_value(w, p, v, "Declared model limits", |e| {
            let d = e.graph()?.definition()?;
            Ok(d.limits.into_iter().map(|(key, text)| format!("{key} · {text}"))
                .collect::<Vec<_>>().join("\n"))
        });
        let row = look::wrap_row(w, p);
        action(w, row, v, "Use graph", move |w, _, s| {
            attach(&s.work.library, &string(w, map))
        });
        action(w, row, v, "Inspect generated model", |_, _, s| {
            let mut e = s.work.library.composer.borrow_mut();
            e.graph()?;
            e.inspected = !e.inspected;
            Ok(String::new())
        });
        inspect(w, p, v);
        records::section(w, p, v, "Response plot", response::controls);
        keep::distribution(w, p, v);
    });
}

fn inspect(w: &mut World, p: NodeIdx, v: &Rc<Castle>) {
    let [page] = fields(w, p, [("Model page", "1", 62.)]);
    let view = v.clone();
    look::status(w, p, "Generated model", move |w| {
        let Some(s) = view.shared(w) else {
            return "No model".into();
        };
        let _ = w.get(s.turn);
        let e = s.work.library.composer.borrow();
        if !e.inspected {
            return "Inspect the generated model to read its source.".into();
        }
        let bytes = match e.graph().and_then(|g| g.bytes()) {
            Ok(b) => b,
            Err(why) => return why.into(),
        };
        let text = String::from_utf8_lossy(&bytes);
        let n = string(w, page).parse::<usize>().unwrap_or(0);
        let pages = text.chars().count().div_ceil(900);
        if !(1..=pages).contains(&n) {
            return format!("Select a page from 1 to {pages}.").into();
        }
        let excerpt = text
            .chars()
            .skip((n - 1) * 900)
            .take(900)
            .collect::<String>();
        format!("Page {n}/{pages} · {}\n{excerpt}", sha256_hex(&bytes)).into()
    });
}
fn inputs(w: &mut World, p: NodeIdx, v: &Rc<Castle>) {
    let form = fields(
        w,
        p,
        [
            ("Input name", "track", 110.),
            ("SI unit", "ohm", 78.),
            ("Lower bound", "1", 86.),
            ("Upper bound", "1000000", 96.),
            ("Default or initial", "10000", 120.),
        ],
    );
    let row = look::wrap_row(w, p);
    for (label, mode) in [
        ("Set parameter", 0),
        ("Set numeric control", 1),
        ("Set toggle", 2),
        ("Remove input", 3),
    ] {
        action(w, row, v, label, move |w, _, s| {
            let [key, unit, lo, hi, start] = values(w, form);
            let edit = match mode {
                2 => Edit::Toggle {
                    key,
                    initial: flag(&start)?,
                },
                3 => Edit::RemoveInput(key),
                _ => {
                    let range = [number(&lo, "Lower bound")?, number(&hi, "Upper bound")?];
                    if mode == 1 {
                        Edit::Knob {
                            key,
                            unit,
                            range,
                            initial: number(&start, "Initial")?,
                        }
                    } else {
                        Edit::Parameter {
                            key,
                            unit,
                            range,
                            default: (!start.is_empty())
                                .then(|| number(&start, "Default"))
                                .transpose()?,
                        }
                    }
                }
            };
            s.work.library.composer.borrow_mut().edit(edit)
        });
    }
    let [field] = fields(w, p, [("Nominal field", "Value", 145.)]);
    let links = look::wrap_row(w, p);
    for (label, bind) in [("Bind sheet field", true), ("Clear field binding", false)] {
        action(w, links, v, label, move |w, _, s| {
            s.work.library.composer.borrow_mut().edit(Edit::BindField {
                key: string(w, form[0]),
                field: bind.then(|| string(w, field)),
            })
        });
    }
    look::status(w, p, "Input rules", |_| {
        "Use unit 1 for ratios. Leave a parameter default empty to require a value on the sheet. A toggle starts at true or false.".into()
    });
    show_value(w, p, v, "Declared inputs", |ed| {
        let d = ed.graph()?.definition()?;
        let mut notes = d
            .parameters
            .iter()
            .map(|(key, s)| {
                format!(
                    "{key} · {}–{} {} · {}{}",
                    s.min,
                    s.max,
                    s.unit,
                    s.default
                        .map(|x| format!("default {x}"))
                        .unwrap_or_else(|| "required".into()),
                    s.field
                        .as_ref()
                        .map(|f| format!(" · sheet field {f}"))
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>();
        for (key, c) in d.controls {
            notes.push(match c {
                model::ControlSpec::Numeric {
                    unit,
                    min,
                    max,
                    initial,
                } => format!("{key} · {min}–{max} {unit} · starts at {initial}"),
                model::ControlSpec::Boolean { initial } => {
                    format!("{key} · switch · starts at {initial}")
                }
            });
        }
        Ok(notes.join("\n"))
    });
}
fn curves(w: &mut World, p: NodeIdx, v: &Rc<Castle>) {
    let form = fields(
        w,
        p,
        [
            ("Curve name", "taper", 110.),
            ("Input unit", "1", 82.),
            ("Output unit", "1", 82.),
            ("Curve samples", "0,0; 0.5,0.1; 1,1", 245.),
        ],
    );
    let row = look::wrap_row(w, p);
    action(w, row, v, "Set curve", move |w, _, s| {
        let [key, x, y, raw] = values(w, form);
        s.work.library.composer.borrow_mut().edit(Edit::Table {
            key,
            units: [x, y],
            points: pairs(&raw)?,
        })
    });
    action(w, row, v, "Remove curve", move |w, _, s| {
        s.work
            .library
            .composer
            .borrow_mut()
            .edit(Edit::RemoveCurve(string(w, form[0])))
    });
    show_value(w, p, v, "Linear tables", |ed| {
        let d = ed.graph()?.definition()?;
        Ok(d.tables
            .iter()
            .map(|(name, t)| {
                format!(
                    "{name} · {} to {} · {} points",
                    t.input_unit,
                    t.output_unit,
                    t.points.len()
                )
            })
            .collect::<Vec<_>>()
            .join(" · "))
    });
}

fn pins(ed: &Editor) -> Result<[String; 2], String> {
    ed.selection
        .clone()
        .try_into()
        .map_err(|_| "Pick two terminals in connection order first.".into())
}
fn term(raw: &str) -> Term {
    match raw.parse::<f64>() {
        Ok(x) => Term::Constant(x),
        Err(_) => Term::Input(raw.to_owned()),
    }
}
fn first(mode: u8, value: String, driver: String, table: String) -> Term {
    match mode {
        1 | 2 if table.is_empty() => Term::Scale {
            value,
            ratio: driver,
            invert: mode == 2,
        },
        1 | 2 => Term::Taper {
            value,
            table,
            input: driver,
            invert: mode == 2,
        },
        3 => Term::Table {
            table,
            input: driver,
        },
        _ => term(&value),
    }
}
fn wiring(w: &mut World, p: NodeIdx, v: &Rc<Castle>) {
    let [node, page] = fields(
        w,
        p,
        [
            ("Private node", "middle", 120.),
            ("Terminal page", "1", 60.),
        ],
    );
    let row = look::wrap_row(w, p);
    for (label, remove) in [("Add node", false), ("Remove node", true)] {
        action(w, row, v, label, move |w, _, s| {
            let key = string(w, node);
            s.work.library.composer.borrow_mut().edit(if remove {
                Edit::RemoveNode(key)
            } else {
                Edit::AddNode(key)
            })
        });
    }
    show_value(w, p, v, "Wiring selection", |ed| {
        let d = ed.graph()?.definition()?;
        let selected = match ed.selection.as_slice() {
            [] => "Pick the first terminal".to_owned(),
            [a] => format!("{a} → pick the second terminal"),
            others => others.join(" → "),
        };
        Ok(format!(
            "{selected} · {} external · {} private · {} terminal pages",
            d.ports.len(),
            d.private().len(),
            (d.ports.len() + d.private().len()).div_ceil(16)
        ))
    });
    let terminals = look::wrap_row(w, p);
    let view = v.clone();
    let buttons = v.clone();
    look::keyed(
        w,
        terminals,
        move |w| {
            let Some(s) = view.shared(w) else {
                return vec![];
            };
            let _ = w.get(s.turn);
            let editor = s.work.library.composer.borrow();
            let Ok(d) = editor.graph().and_then(|g| g.definition()) else {
                return vec![];
            };
            let page = string(w, page).parse::<usize>().unwrap_or(1).max(1);
            d.ports
                .iter()
                .chain(d.private())
                .enumerate()
                .skip((page - 1).saturating_mul(16))
                .take(16)
                .map(|(i, key)| (i + 1, key.clone(), i >= d.ports.len()))
                .collect()
        },
        move |w, parent, (i, key, private)| {
            let name = key.clone();
            let badge = if *private { "○" } else { "□" };
            action(
                w,
                parent,
                &buttons,
                &format!("{badge} {i} {key}"),
                move |_, _, s| s.work.library.composer.borrow_mut().select_node(&name),
            )
        },
    );
    diagram::wires(w, p, v);
    let form = fields(
        w,
        p,
        [
            ("Element id", "body", 112.),
            ("First value or input", "1000", 116.),
            ("Second value or input", "0", 116.),
            ("Switch gate", "closed", 100.),
        ],
    );
    let [driver, curve] = fields(
        w,
        p,
        [
            ("Ratio or curve input", "position", 132.),
            ("Curve to apply", "", 122.),
        ],
    );
    let mode = w.signal(0u8);
    let options = look::wrap_row(w, p);
    const MODES: [&str; 4] = [
        "Direct value",
        "Value × ratio",
        "Value × (1 − ratio)",
        "Curve output",
    ];
    for (i, title) in MODES.iter().enumerate() {
        look::button(w, options, title, move |w| w.set(mode, i as u8));
    }
    look::status(w, p, "Value rule", move |w| {
        format!("{} · enter SI values or declared names. A curve can supply the ratio. The second field sets the initial state, off resistance or thermal voltage.",MODES[w.get(mode) as usize]).into()
    });
    let palette = look::wrap_row(w, p);
    for primitive in model::REGISTRY {
        let kind = primitive.kind;
        action(w, palette, v, &format!("Place {kind}"), move |w, _, s| {
            let [key, a, b, gate] = values(w, form);
            let mut editor = s.work.library.composer.borrow_mut();
            let mut terms = vec![first(w.get(mode), a, string(w, driver), string(w, curve))];
            if primitive.numeric.len() > 1 {
                terms.push(term(&b));
            }
            let edit = Edit::Element {
                key,
                kind: kind.into(),
                pins: pins(&editor)?,
                values: terms,
                gate: (!primitive.boolean.is_empty()).then_some(gate),
            };
            editor.edit(edit)
        });
    }
    action(w, palette, v, "Reconnect element", move |w, _, s| {
        let mut editor = s.work.library.composer.borrow_mut();
        let edit = Edit::Reconnect {
            key: string(w, form[0]),
            pins: pins(&editor)?,
        };
        editor.edit(edit)
    });
    action(w, palette, v, "Remove element", move |w, _, s| {
        s.work
            .library
            .composer
            .borrow_mut()
            .edit(Edit::Disconnect(string(w, form[0])))
    });
    look::status(w, p, "Element fields", |_| {
        model::REGISTRY
            .iter()
            .map(|x| {
                format!(
                    "{} · {}",
                    x.kind,
                    x.numeric
                        .iter()
                        .map(|f| format!("{} ({})", f.name, f.dimension))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
            .into()
    });
}
