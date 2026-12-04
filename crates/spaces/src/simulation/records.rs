use super::{Castle, Command, Operation as Op, PREFIX, editing::text, sections::entry};
use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, Role, Semantics},
    runs::RunState,
    style::{LayoutStyle, Sizing},
    world::{FieldBinding, World},
};
use lince_controls::look;
use serde_json::{Value, json};
use std::rc::Rc;

/// The captions of "Record changes" (13 px) and its editors' width (460), as the old.
const CAPTION: f32 = 13.;
const WIDTH: f32 = 460.;
/// The captured value shown before "Show full captured value".
const PREVIEW: usize = 512;
/// The fields a change edits, in the old order: the button, the captured key.
const FIELDS: [(&str, &str); 6] = [
    ("Title", "head"),
    ("Description", "body"),
    ("Quantity", "quantity"),
    ("Appointment", "work"),
    ("Slug", "slug"),
    ("Relation", "assertions"),
];

/// The old Record changes form (`records_ui::Form`): the field chosen, the change being updated
/// (none: a new one), and what its editors hold.
#[derive(Clone)]
pub(super) struct RecordForm {
    field: usize,
    selected: Option<String>,
    value: String,
    start: String,
    due: String,
    estimate: String,
    predicate: String,
    object: String,
    quantity: String,
    unit: String,
    after: String,
    horizon: String,
    expanded: bool,
}
impl Default for RecordForm {
    fn default() -> Self {
        Self {
            field: 0,
            selected: None,
            value: String::new(),
            start: String::new(),
            due: String::new(),
            estimate: String::new(),
            predicate: "related".into(),
            object: String::new(),
            quantity: String::new(),
            unit: String::new(),
            after: "0".into(),
            horizon: "720".into(),
            expanded: false,
        }
    }
}

/// A number of hours as milliseconds (the old `milliseconds`).
fn milliseconds(hours: &str) -> Result<u64, String> {
    let h: f64 = hours
        .trim()
        .parse()
        .map_err(|_| "Choose a finite nonnegative number of hours".to_string())?;
    let ms = h * 3_600_000.;
    if !ms.is_finite() || ms < 0. || ms > i64::MAX as f64 {
        return Err("Choose a finite nonnegative number of hours".into());
    }
    Ok(ms.round() as u64)
}

/// Milliseconds since 1970 as the old `to_rfc3339` wrote them (UTC).
fn rfc3339(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, mi, s, milli) = (
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000,
    );
    if milli == 0 {
        format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}+00:00")
    } else {
        format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{milli:03}+00:00")
    }
}

impl Castle {
    fn record_form(&self, w: &mut World, f: impl FnOnce(&mut RecordForm)) {
        f(&mut self.record_form.borrow_mut());
        let n = w.peek(self.record_rev).unwrap_or(0);
        w.set(self.record_rev, n.wrapping_add(1));
    }

    /// The form's editors from captured Record `record` for its field (the old `fill`).
    fn fill(&self, form: &mut RecordForm, record: &Value) {
        let key = FIELDS[form.field].1;
        form.value = match key {
            "quantity" => (self.types.amount_text)(&record[key]).unwrap_or_default(),
            "head" | "body" | "slug" => text(&record[key]),
            _ => String::new(),
        };
        let work = &record["work"];
        form.start = text(&work["start"]);
        form.due = text(&work["due"]);
        form.estimate = work["estimate_min"]
            .as_f64()
            .map(|v| v.to_string())
            .unwrap_or_default();
        form.predicate = "related".into();
        form.object.clear();
        form.quantity.clear();
        form.unit.clear();
    }

    /// A captioned editor of the form: the 13 px caption beside a 460 wide editor in its own
    /// row (four lines for a description), kept in the form as it is typed.
    fn record_input(
        self: &Rc<Self>,
        w: &mut World,
        parent: NodeIdx,
        name: &str,
        value: &str,
        lines: bool,
        keep: fn(&mut RecordForm, String),
    ) {
        let line = Castle::row(w, parent);
        if !lines {
            let c = self.clone();
            self.line_editor(w, line, name, CAPTION, WIDTH, value, 65_536, move |_, v| {
                keep(&mut c.record_form.borrow_mut(), v)
            });
            return;
        }
        look::label(w, line, CAPTION, look::INK, name);
        let height = 4. * super::controls::EDITOR_TEXT * 1.2 + 2. * super::controls::LINE_PAD;
        let f = w.field(
            line,
            LayoutStyle::default()
                .w(Sizing::Fixed(WIDTH))
                .h(Sizing::Fixed(height))
                .pad_xy(super::controls::LINE_PAD, 0.)
                .clip(),
            Castle::editor_visual(),
            look::text(super::controls::EDITOR_TEXT, look::INK),
            FieldBinding::Local,
            true,
        );
        w.semantics(
            f,
            Semantics {
                role: Role::TextInput,
                name: Some(name.into()),
                ..Default::default()
            },
        );
        if let Some(field) = w.fields.get_mut(&f) {
            field.field.max_chars = 262_144;
        }
        if !value.is_empty() {
            w.set_field_text(f, value);
        }
        let c = self.clone();
        w.effect(move |w| {
            let text = w
                .field_value(f)
                .map(|(v, _)| v.to_string())
                .unwrap_or_default();
            keep(&mut c.record_form.borrow_mut(), text);
        });
    }

    /// The old "Record changes" (`records_ui::render`): a button that opens and closes it (closed
    /// at first); open, "Record UID or slug" and the two captures; with a captured base, how the
    /// live Records compare, the base's time, a button per captured Record, the fields, the
    /// captured value, the proposed value's editors, "Apply in this simulation after hours", "Add
    /// proposed change" (or "Update …") and "New change", a row per change (pressed, the form
    /// takes it; Remove, Move earlier, Move later), and the simulation window in hours.
    pub(super) fn records(self: &Rc<Self>, w: &mut World, parent: NodeIdx, scenario: &Value) {
        let open = w.peek(self.records_open).unwrap_or(false);
        let c = self.clone();
        Castle::button(
            w,
            parent,
            if open {
                "Hide Record changes"
            } else {
                "Record changes"
            },
            move |w| w.set(c.records_open, !open),
        );
        if !open {
            return;
        }
        let record = self.draft.borrow().record.clone();
        let line = Castle::row(w, parent);
        self.line_editor(
            w,
            line,
            "Record UID or slug",
            CAPTION,
            WIDTH,
            &record,
            65_536,
            |c, v| c.draft.borrow_mut().record = v,
        );
        self.buttons(
            w,
            parent,
            &[
                ("Capture Record from base", Op::Capture),
                ("Capture fresh current base", Op::Recapture),
            ],
        );
        let proposal = &scenario["proposal"];
        let Some(records) = proposal["records"].as_array() else {
            look::label(
                w,
                parent,
                CAPTION,
                look::INK,
                "Capture a base to try edits without saving them to your live Records.",
            );
            return;
        };
        let selected = records
            .iter()
            .filter_map(|r| Some((r["uid"].as_str()?.into(), r["revision"].as_i64()?)))
            .collect();
        if let Ok(spec) = serde_json::to_string(&Command::Observe { records: selected }) {
            let id = w.run(Some(self.item), None, &format!("{PREFIX}{spec}"));
            let n = w.bound_label(
                parent,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(CAPTION, look::INK),
                move |w| {
                    let Some(s) = w.run_state(id) else {
                        return "Checking captured Records against the live Cell".into();
                    };
                    if let RunState::Failed(reason) = s {
                        return reason.clone();
                    }
                    s.progress()
                        .and_then(|p| p.note.clone())
                        .unwrap_or_else(|| "Checking captured Records against the live Cell".into())
                },
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some("Original Record revisions".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            w.on_cleanup(move |w| w.forget_run(id));
        }
        look::label(
            w,
            parent,
            CAPTION,
            look::INK,
            &format!(
                "Captured base · {}",
                proposal["base_ms"]
                    .as_i64()
                    .map(rfc3339)
                    .unwrap_or_default()
            ),
        );
        let row = Castle::row(w, parent);
        for r in records {
            let (c, uid, record) = (self.clone(), text(&r["uid"]), r.clone());
            Castle::button(
                w,
                row,
                &text(&r["head"]).chars().take(40).collect::<String>(),
                move |w| {
                    c.draft.borrow_mut().record = uid.clone();
                    let c2 = c.clone();
                    c.record_form(w, |f| {
                        f.selected = None;
                        c2.fill(f, &record);
                    });
                },
            );
        }
        let row = Castle::row(w, parent);
        for (i, (label, _)) in FIELDS.iter().enumerate() {
            let (c, records) = (self.clone(), records.clone());
            Castle::button(w, row, label, move |w| {
                let target = c.draft.borrow().record.clone();
                let c2 = c.clone();
                c.record_form(w, |f| {
                    f.field = i;
                    if f.selected.is_none()
                        && let Some(r) = records.iter().find(|r| r["uid"] == target.as_str())
                    {
                        c2.fill(f, r);
                    }
                });
            });
        }
        let form = self.record_form.borrow().clone();
        let key = FIELDS[form.field].1;
        let captured = records
            .iter()
            .find(|r| r["uid"] == record.as_str() || r["slug"] == record.as_str());
        if let Some(r) = captured {
            let original = match key {
                "quantity" => (self.types.amount_text)(&r[key]).unwrap_or_default(),
                "work" | "assertions" => serde_json::to_string_pretty(&r[key]).unwrap_or_default(),
                _ => text(&r[key]),
            };
            let long = original.chars().count() > PREVIEW;
            let preview: String = if form.expanded {
                original.clone()
            } else {
                original.chars().take(PREVIEW).collect()
            };
            look::paragraph(
                w,
                parent,
                CAPTION,
                look::INK,
                &format!("Captured value\n{preview}"),
            );
            if long {
                let c = self.clone();
                Castle::button(
                    w,
                    parent,
                    if form.expanded {
                        "Collapse captured value"
                    } else {
                        "Show full captured value"
                    },
                    move |w| c.record_form(w, |f| f.expanded = !f.expanded),
                );
            }
        }
        match key {
            "work" => {
                self.record_input(
                    w,
                    parent,
                    "Proposed start (date or timestamp; empty clears)",
                    &form.start,
                    false,
                    |f, v| f.start = v,
                );
                self.record_input(
                    w,
                    parent,
                    "Proposed due (date or timestamp; empty clears)",
                    &form.due,
                    false,
                    |f, v| f.due = v,
                );
                self.record_input(
                    w,
                    parent,
                    "Estimated minutes (empty clears)",
                    &form.estimate,
                    false,
                    |f, v| f.estimate = v,
                );
            }
            "assertions" => {
                self.record_input(w, parent, "Predicate", &form.predicate, false, |f, v| {
                    f.predicate = v
                });
                self.record_input(
                    w,
                    parent,
                    "Object Record UID or slug (optional)",
                    &form.object,
                    false,
                    |f, v| f.object = v,
                );
                self.record_input(
                    w,
                    parent,
                    "Exact relation quantity (optional)",
                    &form.quantity,
                    false,
                    |f, v| f.quantity = v,
                );
                self.record_input(w, parent, "Unit (optional)", &form.unit, false, |f, v| {
                    f.unit = v
                });
            }
            _ => self.record_input(
                w,
                parent,
                "Proposed value",
                &form.value,
                key == "body",
                |f, v| f.value = v,
            ),
        }
        self.record_input(
            w,
            parent,
            "Apply in this simulation after hours",
            &form.after,
            false,
            |f, v| f.after = v,
        );
        let row = Castle::row(w, parent);
        let c = self.clone();
        Castle::button(
            w,
            row,
            if form.selected.is_some() {
                "Update proposed change"
            } else {
                "Add proposed change"
            },
            move |w| c.apply_change(w),
        );
        let c = self.clone();
        Castle::button(w, row, "New change", move |w| {
            c.record_form(w, |f| {
                f.selected = None;
                f.after = "0".into();
            })
        });
        for change in proposal["changes"].as_array().into_iter().flatten() {
            let row = Castle::row(w, parent);
            let id = text(&change["id"]);
            let hours = change["after_ms"].as_f64().unwrap_or(0.) / 3_600_000.;
            let (c, chosen) = (self.clone(), change.clone());
            Castle::button(
                w,
                row,
                &format!("{id} · {} · {hours} hours", text(&change["record"])),
                move |w| c.select_change(w, &chosen),
            );
            let (c, gone) = (self.clone(), id.clone());
            Castle::button(w, row, "Remove", move |w| {
                let ok = c.apply(w, |s| {
                    entry(&mut s["proposal"], "changes")?.retain(|ch| ch["id"] != gone.as_str());
                    Ok(())
                });
                if ok && c.record_form.borrow().selected.as_deref() == Some(gone.as_str()) {
                    c.record_form(w, |f| f.selected = None);
                }
            });
            for (label, later) in [("Move earlier", false), ("Move later", true)] {
                let (c, id) = (self.clone(), id.clone());
                Castle::button(w, row, label, move |w| {
                    c.edit(w, |s| {
                        let changes = entry(&mut s["proposal"], "changes")?;
                        let i = changes
                            .iter()
                            .position(|ch| ch["id"] == id.as_str())
                            .ok_or("Change is missing")?;
                        let j = if later {
                            i.checked_add(1).filter(|j| *j < changes.len())
                        } else {
                            i.checked_sub(1)
                        };
                        if let Some(j) = j {
                            let at = changes[i]["after_ms"].clone();
                            changes[i]["after_ms"] = changes[j]["after_ms"].clone();
                            changes[j]["after_ms"] = at;
                            changes.swap(i, j);
                        }
                        Ok(())
                    })
                });
            }
        }
        self.record_input(
            w,
            parent,
            "Simulation window in hours",
            &form.horizon,
            false,
            |f, v| f.horizon = v,
        );
        let c = self.clone();
        Castle::button(w, parent, "Set simulation window", move |w| {
            let hours = c.record_form.borrow().horizon.clone();
            c.edit(w, |s| {
                let start = s["start_ms"].as_i64().ok_or("The scenario has no start")?;
                let span = i64::try_from(milliseconds(&hours)?).map_err(|_| "Window overflow")?;
                s["end_ms"] = json!(start.checked_add(span).ok_or("Window overflow")?);
                Ok(())
            });
        });
    }

    /// A press on a change: the form takes its Record, field, values and time (the old `Select`).
    fn select_change(self: &Rc<Self>, w: &mut World, change: &Value) {
        let edit = &change["edit"];
        let (kind, mutation) = (edit["kind"].as_str().unwrap_or(""), &edit["mutation"]);
        let field = match (kind, mutation["kind"].as_str().unwrap_or("")) {
            ("text", _) if !edit["body"].is_null() => 1,
            ("text", _) => 0,
            ("property", "quantity") => 2,
            ("work", _) => 3,
            ("property", "slug") => 4,
            ("property", "assertion") => 5,
            _ => {
                w.set(
                    self.note,
                    "Edit this advanced property through the scenario JSON".into(),
                );
                return;
            }
        };
        self.draft.borrow_mut().record = text(&change["record"]);
        let change = change.clone();
        self.record_form(w, move |f| {
            f.field = field;
            f.selected = Some(text(&change["id"]));
            f.after = (change["after_ms"].as_f64().unwrap_or(0.) / 3_600_000.).to_string();
            match field {
                0 => f.value = text(&edit_of(&change)["head"]),
                1 => f.value = text(&edit_of(&change)["body"]),
                2 | 4 => f.value = text(&edit_of(&change)["mutation"]["value"]),
                3 => {
                    let v = &edit_of(&change)["value"];
                    f.start = text(&v["start"]);
                    f.due = text(&v["due"]);
                    f.estimate = v["estimate_min"]
                        .as_f64()
                        .map(|v| v.to_string())
                        .unwrap_or_default();
                }
                _ => {
                    let m = &edit_of(&change)["mutation"];
                    f.predicate = text(&m["predicate"]);
                    f.object = text(&m["object"]);
                    f.quantity = text(&m["quantity"]);
                    f.unit = text(&m["unit"]);
                }
            }
        });
    }

    /// "Add proposed change" / "Update proposed change" (the old `Apply`): the change of the
    /// chosen field from the editors, after the hours given, new or in place of the one chosen.
    fn apply_change(self: &Rc<Self>, w: &mut World) {
        let form = self.record_form.borrow().clone();
        let target = self.draft.borrow().record.clone();
        let types = self.types;
        let mut chosen = None;
        let ok = self.apply(w, |s| {
            let records = s["proposal"]["records"].as_array().ok_or("Capture a base first")?;
            let record = records.iter().find(|r| r["uid"] == target.as_str() || r["slug"] == target.as_str()).ok_or("Capture this Record before adding a change")?.clone();
            let optional = |v: &str| (!v.trim().is_empty()).then(|| v.trim().to_owned());
            let edit = match FIELDS[form.field].1 {
                "head" => json!({"kind":"text","head":form.value,"body":null}),
                "body" => json!({"kind":"text","head":null,"body":form.value}),
                "quantity" => json!({"kind":"property","mutation":{"kind":"quantity","value":(types.decimal)(form.value.trim())?}}),
                "slug" => json!({"kind":"property","mutation":{"kind":"slug","value":optional(&form.value)}}),
                "assertions" => json!({"kind":"property","mutation":{"kind":"assertion","predicate":form.predicate.trim(),"object":optional(&form.object),"quantity":optional(&form.quantity),"unit":optional(&form.unit)}}),
                _ => {
                    let mut work = record["work"].clone();
                    if work.is_null() {
                        work = json!({});
                    }
                    let object = work.as_object_mut().ok_or("Captured Work metadata is invalid")?;
                    for (key, v) in [("start", &form.start), ("due", &form.due)] {
                        match optional(v) {
                            Some(v) => { object.insert(key.into(), json!(v)); }
                            None => { object.remove(key); }
                        }
                    }
                    match optional(&form.estimate) {
                        Some(e) => {
                            let e: f64 = e.parse().ok().filter(|e: &f64| e.is_finite() && *e >= 0.).ok_or("Choose a finite nonnegative estimate")?;
                            object.insert("estimate_min".into(), json!(e));
                        }
                        None => { object.remove("estimate_min"); }
                    }
                    json!({"kind":"work","value":work})
                }
            };
            let id = form.selected.clone().unwrap_or_else(|| (types.uid)("e"));
            let change = json!({"id":id,"record":record["uid"],"after_ms":milliseconds(&form.after)?,"edit":edit});
            let changes = entry(&mut s["proposal"], "changes")?;
            match changes.iter_mut().find(|ch| ch["id"] == id.as_str()) {
                Some(existing) => *existing = change,
                None => changes.push(change),
            }
            chosen = Some(id);
            Ok(())
        });
        if ok {
            self.record_form(w, |f| f.selected = chosen);
        }
    }
}

fn edit_of(change: &Value) -> &Value {
    &change["edit"]
}
