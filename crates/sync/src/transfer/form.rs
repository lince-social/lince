use super::detail::{disclosure, review, review_object};
use super::*;
use model::FieldKind;

const LINES: f32 = 4.;

fn collect(w: &W, f: &mut Form, inputs: &[(usize, Node)]) {
    for (i, n) in inputs {
        if let Some(field) = f.fields.get_mut(*i) {
            field.value = w.field_text(*n).unwrap_or_default().to_owned();
        }
    }
}
fn formula_scope(w: &mut W, parent: Node, form: &Form) {
    let receiver = model::text(&form.data, "person");
    let occurrence = model::text(&form.data, "occurrence");
    look::paragraph(
        w,
        parent,
        look::BODY,
        look::INK,
        &format!("Receiver {receiver} · Occurrence {occurrence}"),
    );
    look::paragraph(
        w,
        parent,
        look::SMALL,
        look::MUTED,
        "Use incoming() for the received quantity. Saving replaces the formula for this occurrence only. An exchange policy takes priority. This does not settle the transfer.",
    );
}

fn fresh() -> String {
    nucleus::new_uid("transfer-ui")
}
fn effect_fields(f: &mut Form) {
    f.fields.clear();
    for index in 0..model::array(&f.data, "effects").len() {
        let prefix = format!("/effects/{index}");
        if f.data["effects"][index].get("private_ratio").is_none() {
            f.data["effects"][index]["private_ratio"] = Value::Null;
        }
        f.field(
            &format!("{prefix}/record"),
            &format!("Effect {} · My Record or Need", index + 1),
            model::fields::reference("record"),
        );
        f.field(
            &format!("{prefix}/mode"),
            "How it changes",
            model::fields::choice(&["quantity", "fulfilment"]),
        );
        f.field(
            &format!("{prefix}/private_ratio"),
            "Change per agreed unit (optional)",
            FieldKind::Optional,
        );
        f.field(
            &format!("{prefix}/formula"),
            "Formula (when the ratio is blank)",
            FieldKind::Text,
        );
    }
}

pub(super) fn mount(c: &Ctx, w: &mut W, place: Node) {
    let well = w.node(
        place,
        NodeKind::Scroll,
        look::column_layout()
            .h(Sizing::Fill(1.))
            .pad(WELL_PAD)
            .gap(look::COLUMN_GAP)
            .scroll_y(),
        Visual::NONE,
    );
    let c = c.clone();
    w.effect(move |w| {
        let raw = w.get(c.form);
        w.get(c.viewer);
        let picks = w.get(c.picks);
        let c = c.clone();
        w.untrack(|w| {
            let Ok(f) = serde_json::from_value::<Form>(raw.clone()) else {
                look::paragraph(
                    w,
                    well,
                    look::SMALL,
                    look::INK,
                    "This form can no longer be read.",
                );
                let form = c.form;
                button(w, well, look::tr(look::Tr::Cancel), move |w| {
                    w.set(form, Value::Null)
                });
                return;
            };
            view(&c, w, well, f, &raw, &picks);
        });
    });
}

#[allow(clippy::too_many_lines)]
fn view(c: &Ctx, w: &mut W, parent: Node, f: Form, raw: &Value, picks: &(usize, Vec<Value>)) {
    let heading = look::wrap_row(w, parent);
    look::label(w, heading, look::TITLE, look::INK, &f.title);
    if model::workflows::ACTIVITIES.contains(&f.preset.as_str()) {
        look::paragraph(
            w,
            parent,
            look::SMALL,
            look::INK,
            "Choose the contribution, its unit and who provides it. A Need may request attention or participation so you can contribute. Private Record effects are reviewed separately; this draft grants no agreement, delivery or sharing.",
        );
    }
    if f.data["action"] == model::actions::RECEIVER_FORMULA {
        formula_scope(w, parent, &f);
    }
    if f.mode == "counteroffer-transfer" {
        look::paragraph(
            w,
            parent,
            look::SMALL,
            look::INK,
            "Unavailable fields and private source settings stay unchanged.",
        );
    }
    let form = c.form;
    let result = c.result;
    button(w, heading, look::tr(look::Tr::Cancel), move |w| {
        w.set(form, Value::Null)
    });
    let inputs: Rc<RefCell<Vec<(usize, Node)>>> = Default::default();
    let base = Rc::new(f.clone());
    let status = c.panel.status;
    let edit = {
        let inputs = inputs.clone();
        let base = base.clone();
        Rc::new(
            move |w: &mut W, change: &dyn Fn(&mut Form) -> Result<(), String>| {
                let mut f = (*base).clone();
                collect(w, &mut f, &inputs.borrow());
                match change(&mut f) {
                    Ok(()) => w.set(form, encode(f)),
                    Err(e) => w.set(status, e.into()),
                }
            },
        )
    };
    if let Some(step) = f.step {
        let steps = look::wrap_row(w, parent);
        for (index, label) in model::STEPS.iter().enumerate() {
            let edit = edit.clone();
            button(
                w,
                steps,
                &format!(
                    "{}{}. {label}",
                    if step == index { "● " } else { "" },
                    index + 1
                ),
                move |w| {
                    edit(w, &|f| {
                        f.commit_fields()?;
                        if f.step == Some(1) {
                            model::bind_preset(f);
                        }
                        if index == 4 {
                            f.payload()?;
                        }
                        f.step = Some(index);
                        Ok(())
                    })
                },
            );
        }
    }
    if f.step == Some(3) {
        look::paragraph(
            w,
            parent,
            look::SMALL,
            look::INK,
            "Public-history terms are optional and require agreement. They cover receipt fields and retention; live location and private bookkeeping stay separate.",
        );
        let proposed = f.data["public_history"].is_object();
        let edit = edit.clone();
        button(
            w,
            parent,
            if proposed {
                "Remove proposed public-history terms"
            } else {
                "Add optional public-history terms"
            },
            move |w| {
                edit(w, &|f| {
                    f.commit_fields()?;
                    f.data["public_history"] = if proposed {
                        Value::Null
                    } else {
                        serde_json::to_value(nucleus::transfer::public_history::Terms::default())
                            .map_err(|e| format!("Could not prepare public history: {e}"))?
                    };
                    f.fields.clear();
                    f.request_id = fresh();
                    Ok(())
                })
            },
        );
    }
    let policy = f.data["action"] == "set-transfer-private-application-policy";
    if policy {
        look::label(w, parent, look::INPUT, look::INK, "This outcome meets…");
        look::paragraph(
            w,
            parent,
            look::SMALL,
            look::INK,
            "Quantity changes add or deduct stock. Fulfilment meets an outstanding Need up to zero. These choices are private.",
        );
        let controls = look::wrap_row(w, parent);
        let change = |add: bool, index: usize| {
            move |f: &mut Form| -> Result<(), String> {
                f.commit_fields()?;
                if let Some(items) = f.data["effects"].as_array_mut() {
                    if add {
                        if items.len() < 64 {
                            items.push(
                                json!({"record":"","formula":"incoming()","mode":"fulfilment"}),
                            );
                        }
                    } else if index < items.len() {
                        items.remove(index);
                    }
                }
                effect_fields(f);
                f.request_id = fresh();
                f.data["request_id"] = json!(f.request_id);
                Ok(())
            }
        };
        let e = edit.clone();
        button(w, controls, "+ Record or Need", move |w| {
            e(w, &change(true, 0))
        });
        for index in 0..model::array(&f.data, "effects").len() {
            let e = edit.clone();
            button(
                w,
                controls,
                &format!("Remove effect {}", index + 1),
                move |w| e(w, &change(false, index)),
            );
        }
    }
    let people: Vec<(String, String)> = w.untrack(|w| {
        w.with(c.snap, |d| {
            rows(&d["context"], "people")
                .iter()
                .map(|r| (model::text(r, "uid"), model::title(r)))
                .collect()
        })
    });
    for (index, field) in f.fields.iter().enumerate() {
        let choices: Option<(String, Vec<(String, String)>)> = match &field.kind {
            FieldKind::OptionalChoice(list) => Some((
                list.iter()
                    .find(|(v, _)| *v == field.value)
                    .map_or("None".into(), |(_, l)| l.clone()),
                std::iter::once(("None".into(), String::new()))
                    .chain(list.iter().map(|(v, l)| (l.clone(), v.clone())))
                    .collect(),
            )),
            FieldKind::DataChoice(list) => {
                let encoded: Vec<(String, String)> = list
                    .iter()
                    .map(|(v, l)| (l.clone(), v.to_string()))
                    .collect();
                Some((
                    encoded
                        .iter()
                        .find(|(_, v)| *v == field.value)
                        .map_or("Choose a Need".into(), |(l, _)| l.clone()),
                    encoded,
                ))
            }
            FieldKind::Choice(list) => Some((
                model::human(&field.value),
                list.iter().map(|v| (model::human(v), v.clone())).collect(),
            )),
            _ => None,
        };
        if let Some((selected, options)) = choices {
            look::label(w, parent, SMALL, look::INK, &field.label);
            pick(
                w,
                parent,
                &field.label,
                &selected,
                options,
                index,
                edit.clone(),
            );
            continue;
        }
        let group = look::column(w, parent, look::COLUMN_GAP);
        look::label(w, group, SMALL, look::INK, &field.label);
        let multiline = matches!(field.path.as_str(), "/body" | "/formula")
            || field.path.ends_with("/item/description");
        let n = if multiline {
            let n = w.field(
                group,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fixed(
                        LINES * look::INPUT * look::INPUT_LINE_HEIGHT + 2. * look::INPUT_PAD,
                    ))
                    .pad(look::INPUT_PAD),
                look::field_visual(),
                look::input_text(),
                lince_content::world::FieldBinding::Local,
                true,
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::TextInput,
                    name: Some(field.label.as_str().into()),
                    ..Default::default()
                },
            );
            if let Some(s) = w.fields.get_mut(&n) {
                s.field.max_chars = if f.data["action"] == model::actions::RECEIVER_FORMULA {
                    2000
                } else {
                    16384
                };
            }
            if !field.value.is_empty() {
                w.set_field_text(n, &field.value);
            }
            n
        } else {
            look::input(
                w,
                group,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                &field.label,
                &field.value,
                1024,
            )
        };
        if field.path == "/formula"
            && f.data["action"] == model::actions::RECEIVER_FORMULA
            && let Some(quantity) = f.review["quantity"].as_f64()
        {
            look::live_output(
                w,
                group,
                "Formula result",
                look::text(look::SMALL, look::MUTED),
                move |w| {
                    let raw = w.field_value(n).map(|(s, _)| s).unwrap_or_default();
                    if raw.trim().is_empty() {
                        return "Enter a formula to see its result.".into();
                    }
                    match nucleus::transfer::application::validate(&raw).and_then(|formula| {
                        nucleus::transfer::application::evaluate(&formula, quantity)
                    }) {
                        Ok(result) => {
                            format!("For an input of {quantity}, the formula gives {result}.")
                                .into()
                        }
                        Err(e) => e.to_string().into(),
                    }
                },
            );
        }
        inputs.borrow_mut().push((index, n));
        match &field.kind {
            FieldKind::Reference(kind) => {
                let found: Vec<(String, String)> = if picks.0 == index {
                    picks
                        .1
                        .iter()
                        .map(|r| {
                            let uid = model::text(r, "uid");
                            (r["head"].as_str().map_or(uid.clone(), str::to_owned), uid)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                pick(
                    w,
                    parent,
                    "Choose by name",
                    "Choose by name",
                    found,
                    index,
                    edit.clone(),
                );
                let (p, kind, found) = (c.panel.clone(), kind.clone(), c.picks);
                button(w, parent, "Find matching names", move |w| {
                    let query = value(w, n);
                    p.call(
                        w,
                        Request::Transfer(Command::Pick {
                            query,
                            kind: kind.clone(),
                        }),
                        move |w, v| {
                            w.set(found, (index, v.as_array().cloned().unwrap_or_default()))
                        },
                    );
                });
            }
            FieldKind::People => {
                let existing: Vec<&str> = field.value.split(',').map(str::trim).collect();
                let options = people
                    .iter()
                    .filter(|(uid, _)| !existing.contains(&uid.as_str()))
                    .take(40)
                    .map(|(uid, title)| {
                        (
                            title.clone(),
                            if field.value.trim().is_empty() {
                                uid.clone()
                            } else {
                                format!("{}, {uid}", field.value)
                            },
                        )
                    })
                    .collect();
                pick(
                    w,
                    parent,
                    "Add invited Person",
                    "Add invited Person",
                    options,
                    index,
                    edit.clone(),
                );
            }
            FieldKind::Selections(list) => {
                let selected: Vec<&str> = field
                    .value
                    .split(',')
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .collect();
                let options = list
                    .iter()
                    .map(|(uid, label)| {
                        let included = selected.contains(&uid.as_str());
                        let mut values: Vec<&str> =
                            selected.iter().copied().filter(|v| v != uid).collect();
                        if !included {
                            values.push(uid);
                        }
                        (
                            format!("{} {label}", if included { "●" } else { "○" }),
                            values.join(", "),
                        )
                    })
                    .collect();
                pick(
                    w,
                    parent,
                    "Choose included items",
                    "Choose included items",
                    options,
                    index,
                    edit.clone(),
                );
            }
            _ => {}
        }
    }
    if f.step.is_some() {
        w.set(c.editors, inputs.borrow().clone());
        let editors = c.editors;
        w.on_cleanup(move |w| w.set(editors, Vec::new()));
    }
    let action = model::display(&f.data["action"]);
    let lesson = match (f.data["action"].as_str(), f.data["level"].as_u64()) {
        (Some("set-transfer-agreement-level"), Some(1)) => {
            Some(("Check transfer", "check a transfer"))
        }
        (Some("set-transfer-agreement-level"), Some(2)) => {
            Some(("Agree to transfer", "agree to a transfer"))
        }
        (Some("activate-transfer-occurrence"), _) => {
            Some(("Activate occurrence", "activate a transfer"))
        }
        _ => None,
    };
    let submit = {
        let (c, inputs, base) = (c.clone(), inputs.clone(), base.clone());
        Rc::new(move |w: &mut W, op: &'static str| {
            if op == "submit" && lesson.is_some_and(|(_, event)| !w.operation_allowed(event)) {
                return;
            }
            let mut f = (*base).clone();
            collect(w, &mut f, &inputs.borrow());
            if f.data["action"] == model::actions::RECEIVER_FORMULA {
                let mut check = f.clone();
                if let Err(error) = check.commit_fields().and_then(|_| check.payload()) {
                    return c.say(w, &error);
                }
            }
            let Ok(edited) = serde_json::to_value(&f) else {
                return;
            };
            let item = c.panel.item;
            let (form, result, outcome) = (c.form, c.result, c.outcome);
            c.panel.call(
                w,
                Request::Transfer(Command::Edit {
                    form: edited,
                    op: op.into(),
                }),
                move |w, v| {
                    if op == "submit" {
                        w.set(form, Value::Null);
                        w.set(result, pretty(v).into());
                        w.set(outcome, v.clone());
                        if v["confirmed"] == true
                            && let Some((_, event)) = lesson
                        {
                            w.report_operation(item, event);
                        }
                    } else {
                        w.set(form, v.clone());
                    }
                },
            );
        })
    };
    if let Some(step) = f.step {
        if step == 4 && f.mode != "counteroffer-transfer" {
            disclosure(c, w, parent, &f.data, true);
        }
        if let Some((key, label, count)) = match step {
            2 => Some((
                "promises",
                "promise",
                model::array(&f.data, "promises").len(),
            )),
            3 => Some((
                "dependencies",
                "dependency",
                model::array(&f.data, "dependencies").len(),
            )),
            _ => None,
        } {
            let controls = look::wrap_row(w, parent);
            let change = move |add: bool, index: usize| {
                move |f: &mut Form| -> Result<(), String> {
                    f.commit_fields()?;
                    let new = if key == "promises" {
                        model::promise(&model::text(&f.data, "creator"))
                    } else {
                        model::dependency()
                    };
                    if let Some(items) = f.data[key].as_array_mut() {
                        if add {
                            if items.len() < 64 {
                                items.push(new);
                            }
                        } else if index < items.len() {
                            items.remove(index);
                        }
                    }
                    f.fields.clear();
                    f.request_id = fresh();
                    Ok(())
                }
            };
            let e = edit.clone();
            button(
                w,
                controls,
                if step == 2 {
                    "+ Promise"
                } else {
                    "+ Dependency"
                },
                move |w| e(w, &change(true, 0)),
            );
            for index in 0..count {
                let e = edit.clone();
                button(
                    w,
                    controls,
                    &format!("Remove {label} {}", index + 1),
                    move |w| e(w, &change(false, index)),
                );
            }
        }
        if step == 4 {
            review(w, parent, &raw["summary"], 0);
            for promise in model::array(&f.data, "promises") {
                let (row, p, who) = (f.data.clone(), model::text(promise, "uid"), c.person(w));
                button(
                    w,
                    parent,
                    &format!("Simulate {}", model::text(&promise["item"], "title")),
                    move |w| {
                        if let Some(h) = w.ext::<lince_component_hosts::TransferSimulation>() {
                            (h.0)(
                                w,
                                lince_component_hosts::TransferSimulationRequest::Promise {
                                    transfer: row.clone(),
                                    promise_uid: p.clone(),
                                    person: who.clone(),
                                    shared: None,
                                    assumption: 0,
                                    loan: false,
                                },
                            );
                        }
                    },
                );
            }
        }
        let controls = look::wrap_row(w, parent);
        for (label, to) in [
            ("Back", step.checked_sub(1)),
            ("Continue", (step < 4).then_some(step + 1)),
        ] {
            let Some(to) = to else { continue };
            let edit = edit.clone();
            button(w, controls, label, move |w| {
                edit(w, &|f| {
                    f.commit_fields()?;
                    if f.step == Some(1) {
                        model::bind_preset(f);
                    }
                    if to == 4 {
                        f.payload()?;
                    }
                    f.step = Some(to);
                    Ok(())
                })
            });
        }
        if step == 4 {
            let s = submit.clone();
            look::primary_button(w, controls, "Sign and save transfer", move |w| {
                s(w, "submit")
            });
        }
    } else if reviewable(raw) {
        let current = {
            let (inputs, base) = (inputs.clone(), base.clone());
            Rc::new(move |w: &mut W| -> Result<Form, String> {
                let mut f = (*base).clone();
                collect(w, &mut f, &inputs.borrow());
                f.commit_fields()?;
                Ok(f)
            })
        };
        let (c2, ask) = (c.clone(), current.clone());
        button(w, parent, "Refresh review", move |w| match ask(w) {
            Ok(f) => c2.ask_review(w, f),
            Err(e) => c2.say(w, &e),
        });
        preview(c, w, parent, &f, current);
    } else if action == model::actions::RECEIVER_FORMULA {
        let c = c.clone();
        let s = submit.clone();
        look::primary_button(w, parent, "Save private formula", move |w| {
            let current = w.untrack(|w| w.get(c.snap));
            let transfer = rows(&current, "transfers")
                .iter()
                .find(|row| row["uid"].as_str() == f.transfer.as_deref());
            if f.data["person"] != c.person(w)
                || transfer.is_none_or(|t| model::actions::check_receiver_formula(&f, t).is_err())
            {
                return c.say(
                    w,
                    "The occurrence or receiver changed. Reopen the occurrence.",
                );
            }
            s(w, "submit")
        });
    } else if action == "apply-transfer-application" {
        if f.review.is_array() {
            review(w, parent, &f.review, 0);
        }
        review_object(
            w,
            parent,
            [
                ("Changes to my Record", &f.data["expected_local_delta"]),
                (
                    "Earlier changes for this delivery",
                    &f.data["expected_local_cumulative_before"],
                ),
                ("Person", &f.data["person"]),
            ],
        );
        let s = submit.clone();
        look::primary_button(w, parent, "Apply all reviewed changes", move |w| {
            s(w, "submit")
        });
    } else if action == "record-journey-progress" {
        review(w, parent, &f.review, 0);
        let s = submit.clone();
        button(w, parent, &f.title, move |w| s(w, "submit"));
    } else if action == "transfer-receipt" {
        match f.review.as_object() {
            Some(o) => review_object(
                w,
                parent,
                o.iter()
                    .filter(|(k, _)| k.as_str() != "Reviewed request")
                    .map(|(k, v)| (k.as_str(), v)),
            ),
            None => review(w, parent, &f.review, 0),
        }
        if f.data["request"]["kind"] == "authorize_participation" {
            let s = submit.clone();
            look::primary_button(w, parent, "Review current request", move |w| {
                s(w, "review_participation")
            });
            if f.mode == "participation-reviewed" {
                let s = submit.clone();
                look::primary_button(w, parent, "Approve this participation", move |w| {
                    s(w, "submit")
                });
            }
        } else {
            let s = submit.clone();
            button(w, parent, "Confirm", move |w| s(w, "submit"));
        }
    } else {
        if !f.review.is_null() {
            review(w, parent, &f.review, 0);
        }
        let paths: Vec<&str> = f
            .fields
            .iter()
            .filter_map(|x| x.path.strip_prefix('/'))
            .collect();
        review_object(
            w,
            parent,
            f.data
                .as_object()
                .into_iter()
                .flat_map(|o| o.iter())
                .filter(|(k, _)| {
                    !matches!(k.as_str(), "request_id" | "action") && !paths.contains(&k.as_str())
                })
                .map(|(k, v)| (k.as_str(), v)),
        );
        let s = submit.clone();
        button(
            w,
            parent,
            lesson.map_or("Confirm", |(name, _)| name),
            move |w| s(w, "submit"),
        );
    }
    look::status(w, parent, "Transfer result", move |w| w.get(result));
}

fn preview(
    c: &Ctx,
    w: &mut W,
    parent: Node,
    f: &Form,
    current: Rc<dyn Fn(&mut W) -> Result<Form, String>>,
) {
    let part = look::stack(w, parent);
    let (c, f) = (c.clone(), f.clone());
    w.effect(move |w| {
        let raw = w.get(c.preview);
        let (c, current) = (c.clone(), current.clone());
        w.untrack(|w| {
            if raw.is_null() {
                look::paragraph(
                    w,
                    part,
                    look::SMALL,
                    look::INK,
                    "Request a fresh review before confirming.",
                );
                return;
            }
            let review_of = |raw: &Value| {
                if raw["settlement_preview"].is_object() {
                    raw["settlement_preview"].clone()
                } else {
                    raw.clone()
                }
            };
            let preview = review_of(&raw);
            review(w, part, &preview, 0);
            let who = c.person(w);
            if model::actions::reviewed_payload(&f, &preview, &who).is_err() {
                look::paragraph(
                    w,
                    part,
                    look::SMALL,
                    look::INK,
                    "This review is blocked or does not match the selected Person and quantity.",
                );
                return;
            }
            button(w, part, "Use this review", move |w| {
                let raw = w.untrack(|w| w.get(c.preview));
                if raw.is_null() {
                    return c.say(w, "Request a fresh review");
                }
                let who = c.person(w);
                match current(w)
                    .and_then(|f| model::actions::reviewed_payload(&f, &review_of(&raw), &who))
                {
                    Ok(payload) => {
                        let mut reviewed = Form::action("Confirm reviewed changes", payload);
                        reviewed.mode = "reviewed".into();
                        w.set(c.review, Value::Null);
                        w.set(c.form, encode(reviewed));
                    }
                    Err(e) => c.say(w, &e),
                }
            });
        });
    });
}

fn pick(
    w: &mut W,
    parent: Node,
    name: &str,
    selected: &str,
    options: Vec<(String, String)>,
    index: usize,
    edit: Rc<dyn Fn(&mut W, &dyn Fn(&mut Form) -> Result<(), String>)>,
) {
    let labels: Vec<Arc<str>> = options.iter().map(|(l, _)| Arc::from(l.as_str())).collect();
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: selected,
        },
        move |_| labels.clone(),
        |_| None,
        move |w, i| {
            if let Some((_, v)) = options.get(i) {
                let v = v.clone();
                edit(w, &move |f| {
                    if let Some(field) = f.fields.get_mut(index) {
                        field.value = v.clone();
                    }
                    if f.step.is_some() {
                        f.commit_fields()?;
                    }
                    Ok(())
                });
            }
        },
    );
}
