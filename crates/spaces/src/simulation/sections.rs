use super::{Castle, Operation as Op};
use lince_content::{
    reactive::RtExt,
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use serde_json::{Value, json};
use std::rc::Rc;

pub(super) fn number(text: &str) -> Result<u64, String> {
    text.trim()
        .parse()
        .map_err(|_| "Enter a whole nonnegative number".into())
}
pub(super) fn optional<T>(
    text: &str,
    f: impl FnOnce(&str) -> Result<T, String>,
) -> Result<Option<T>, String> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        f(text).map(Some)
    }
}
pub(super) fn entry<'a>(v: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>, String> {
    v[key]
        .as_array_mut()
        .ok_or_else(|| format!("Scenario has no {key} list"))
}

/// The quantity basis a new check starts with, and the name a new quantity check takes.
const STORED: &str = "stored";
const DEFAULT_NAME: &str = "Quantity limit";
/// The form's captions (12 px) and editors (150 wide), as the old.
const FORM_CAPTION: f32 = 12.;
const FORM_WIDTH: f32 = 150.;
/// The comparisons in the old order of "Compare: …".
const COMPARISONS: [&str; 5] = ["less", "at_most", "equal", "at_least", "greater"];
/// The limits' captions (13 px) and editors (200 wide), as the old.
const LIMIT_CAPTION: f32 = 13.;
const LIMIT_WIDTH: f32 = 200.;

/// A name as the old buttons wrote the choice (Rust's names of the variants: `at_least` →
/// `AtLeast`, `every-change` → `EveryChange`).
fn variant(name: &str) -> String {
    name.split(['_', '-'])
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}
/// An evaluation as the old interface printed it: `End`, `At { at_ms: … }`, `EveryChange`,
/// `EveryEvents { every: … }`, `EveryDuration { millis: … }`.
fn debug_evaluation(e: &Value) -> String {
    let kind = e["kind"].as_str().unwrap_or("default");
    match kind {
        "at" => format!("At {{ at_ms: {} }}", e["at_ms"]),
        "every-events" => format!("EveryEvents {{ every: {} }}", e["every"]),
        "every-duration" => format!("EveryDuration {{ millis: {} }}", e["millis"]),
        _ => variant(kind),
    }
}
/// When check `check` is evaluated, as the old row said it (`CheckDefinition::evaluation`: the
/// default is the predicate's own time — its `at_ms`, a quantity check's end, else every change).
fn evaluation_label(check: &Value) -> String {
    let e = &check["options"]["evaluation"];
    if e["kind"].as_str().is_some_and(|k| k != "default") {
        return debug_evaluation(e);
    }
    let p = &check["predicate"];
    debug_evaluation(&match p["kind"].as_str().unwrap_or("") {
        "quantity-equals" | "quantities-equal" | "converged" => {
            json!({"kind":"at","at_ms":p["at_ms"]})
        }
        "quantity" => json!({"kind":"end"}),
        _ => json!({"kind":"every-change"}),
    })
}
/// The interval field's text for evaluation `e` (the old form's).
fn interval_of(e: &Value) -> String {
    ["at_ms", "every", "millis"]
        .iter()
        .find_map(|k| e.get(*k))
        .map(|v| v.to_string())
        .unwrap_or_else(|| "1".into())
}
/// The first `prefix-N` no check of scenario `s` has (the old ids).
fn free_id(s: &Value, prefix: &str) -> String {
    let taken = |id: &str| {
        s["checks"]
            .as_array()
            .is_some_and(|l| l.iter().any(|c| c["id"] == id))
    };
    (1..)
        .map(|i| format!("{prefix}-{i}"))
        .find(|id| !taken(id))
        .unwrap_or_default()
}

/// The old checks form (`checks_ui::Form`): the check it edits (none: a new one), its fields as
/// typed, and its three choices.
#[derive(Clone)]
pub(super) struct CheckForm {
    pub selected: Option<usize>,
    pub name: String,
    pub cell: String,
    pub record: String,
    pub amount: String,
    pub unit: String,
    pub interval: String,
    pub from: String,
    pub until: String,
    pub comparison: &'static str,
    pub evaluation: Value,
    pub quantity: &'static str,
}
impl Default for CheckForm {
    fn default() -> Self {
        Self {
            selected: None,
            name: DEFAULT_NAME.into(),
            cell: "a".into(),
            record: String::new(),
            amount: "0".into(),
            unit: String::new(),
            interval: "1".into(),
            from: String::new(),
            until: String::new(),
            comparison: "at_least",
            evaluation: json!({"kind":"every-change"}),
            quantity: STORED,
        }
    }
}
impl CheckForm {
    /// The form takes check `check`, the `index`th (the old `Select`).
    fn take(&mut self, index: usize, check: &Value) {
        let o = &check["options"];
        let p = &check["predicate"];
        self.selected = Some(index);
        self.name = o["name"].as_str().unwrap_or("").into();
        let e = &o["evaluation"];
        self.evaluation = if e["kind"].is_string() {
            e.clone()
        } else {
            json!({"kind":"default"})
        };
        self.quantity = if o["quantity"] == "available" {
            "available"
        } else {
            STORED
        };
        let time = |v: &Value| v.as_i64().map(|t| t.to_string()).unwrap_or_default();
        self.from = time(&o["window"]["from_ms"]);
        self.until = time(&o["window"]["until_ms"]);
        self.interval = interval_of(&self.evaluation);
        match p["kind"].as_str().unwrap_or("") {
            kind @ ("quantity" | "quantity-equals") => {
                self.cell = p["cell"].as_str().unwrap_or("").into();
                self.record = p["record"].as_str().unwrap_or("").into();
                let value = &p["expected"]["value"];
                self.amount = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                self.unit = p["expected"]["unit"].as_str().unwrap_or("").into();
                self.comparison = if kind == "quantity" {
                    COMPARISONS
                        .iter()
                        .copied()
                        .find(|c| p["comparison"] == *c)
                        .unwrap_or("at_least")
                } else {
                    "equal"
                };
            }
            "nonnegative" => {
                self.cell = p["cell"].as_str().unwrap_or("").into();
                self.record = p["record"].as_str().unwrap_or("").into();
                self.amount = "0".into();
                self.unit.clear();
                self.comparison = "at_least";
            }
            _ => {}
        }
    }
    /// The check the form describes, in scenario `s` (the old `definition`): a check it edits
    /// keeps its id, whether it is on, and a predicate that is no quantity's.
    fn definition(&self, s: &Value, types: &super::Types) -> Result<Value, String> {
        let mut evaluation = self.evaluation.clone();
        match evaluation["kind"].as_str().unwrap_or("") {
            "at" => evaluation["at_ms"] = json!((types.instant)(&self.interval)?),
            "every-events" => evaluation["every"] = json!(number(&self.interval)?),
            "every-duration" => evaluation["millis"] = json!(number(&self.interval)?),
            _ => {}
        }
        let existing = self
            .selected
            .and_then(|i| s["checks"].get(i))
            .filter(|c| c.is_object());
        let id = existing
            .and_then(|c| c["id"].as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| free_id(s, "check"));
        let predicate = match existing.map(|c| &c["predicate"]) {
            Some(p)
                if !matches!(
                    p["kind"].as_str(),
                    Some("quantity" | "nonnegative" | "quantity-equals")
                ) =>
            {
                p.clone()
            }
            _ => {
                json!({"kind":"quantity","cell":self.cell.trim(),"record":self.record.trim(),"comparison":self.comparison,
                "expected":{"value":(types.decimal)(self.amount.trim())?,"unit":(!self.unit.trim().is_empty()).then(||self.unit.trim())}})
            }
        };
        let enabled = existing.is_none_or(|c| c["options"]["enabled"].as_bool().unwrap_or(true));
        let time = |t: &str| optional(t, types.instant);
        Ok(
            json!({"id":id,"predicate":predicate,"options":{"quantity":self.quantity,"name":self.name.trim(),"enabled":enabled,"evaluation":evaluation,
            "window":{"from_ms":time(&self.from)?,"until_ms":time(&self.until)?}}}),
        )
    }
}
impl Castle {
    /// One of the setup's sections, in its own place, always shown and kept current with the
    /// draft: 1 checks, 2 Record changes, 3 limits, 4 transfer assumptions, 5 sharing.
    pub(super) fn section(self: &Rc<Self>, w: &mut World, parent: NodeIdx, which: u8) {
        let gap = if which == 2 { 6. } else { 4. };
        let place = w.node(
            parent,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.)).gap(gap),
            Visual::NONE,
        );
        let c = self.clone();
        let shown = w.memo(move |w| {
            let version = w.get(c.version);
            let (form, open, records) = (
                w.get(c.form_rev),
                w.get(c.records_open),
                w.get(c.record_rev),
            );
            let s = serde_json::from_str::<Value>(&c.draft.borrow().scenario).ok();
            let assumptions = c.draft.borrow().assumptions.clone();
            s.map(|s| match which {
                1 => json!([s["checks"], s["checking"], form]),
                2 => json!([s, open, records]),
                3 => json!(s["limits"]),
                4 => json!([s["inputs"], s["start_ms"], assumptions]),
                5 => json!([version, s]),
                _ => s,
            })
        });
        let c = self.clone();
        w.effect(move |w| {
            let parsed = w.read(shown);
            w.untrack(|w| {
                let draft = c.draft.borrow().scenario.clone();
                let (Some(_), Ok(s)) = (parsed, serde_json::from_str::<Value>(&draft)) else {
                    if which == 1 {
                        look::label(
                            w,
                            place,
                            crate::parts::CAPTION,
                            look::INK,
                            "Correct the scenario before editing checks.",
                        );
                    }
                    return;
                };
                match which {
                    1 => c.checks(w, place, &s),
                    2 => c.records(w, place, &s),
                    3 => c.limits_form(w, place, &s),
                    4 => c.transfers(w, place, &s),
                    5 => c.sharing(w, place, &s),
                    _ => (),
                }
            });
        });
    }
    /// The old limits (`limits_ui::render`): one row of "Rule evaluations" and "Real running
    /// milliseconds (empty = no time limit)", 13 px captions beside 200 wide editors, and "Set
    /// limits"; the 13 px note under it. The other limits stay as the scenario has them.
    fn limits_form(self: &Rc<Self>, w: &mut World, parent: NodeIdx, s: &Value) {
        let line = Castle::row(w, parent);
        let kept = Rc::new(std::cell::RefCell::new([String::new(), String::new()]));
        let fields = [
            ("Rule evaluations", "rule_evaluations"),
            (
                "Real running milliseconds (empty = no time limit)",
                "wall_time_ms",
            ),
        ];
        for (i, (label, key)) in fields.into_iter().enumerate() {
            let value = s["limits"][key]
                .as_u64()
                .map(|v| v.to_string())
                .unwrap_or_default();
            kept.borrow_mut()[i].clone_from(&value);
            let k = kept.clone();
            self.line_editor(
                w,
                line,
                label,
                LIMIT_CAPTION,
                LIMIT_WIDTH,
                &value,
                20,
                move |_, v| k.borrow_mut()[i] = v,
            );
        }
        let c = self.clone();
        Castle::button(w, line, "Set limits", move |w| {
            let [evaluations, wall] = kept.borrow().clone();
            if c.apply(w, |s| {
                s["limits"]["rule_evaluations"] = json!(number(&evaluations)?);
                s["limits"]["wall_time_ms"] = json!(optional(&wall, number)?);
                Ok(())
            }) {
                w.set(c.note, "Limits saved in this setup".into());
            }
        });
        look::paragraph(
            w,
            parent,
            LIMIT_CAPTION,
            look::INK,
            "Limits also stop feedback inside a Rule chain. A limit reports the covered time; it does not prove a cycle. Paused time is excluded.",
        );
    }
    /// The old checks section (`checks_ui::render`): its 16 px title; a row of the quantity basis,
    /// what a failure does, "New quantity check" and the four built-in checks; one row per check
    /// (Enabled / Disabled, its name and evaluation — pressed, the form takes it — and Remove);
    /// the form's three rows of captioned 150 wide editors; its choices and actions; the note.
    fn checks(self: &Rc<Self>, w: &mut World, parent: NodeIdx, s: &Value) {
        look::label(w, parent, look::LEAD, look::INK, "Checks · optional and private");
        let ctl = Castle::row(w, parent);
        let c = self.clone();
        let basis = self.form.borrow().quantity;
        Castle::button(
            w,
            ctl,
            &format!(
                "Quantity: {}",
                if basis == STORED {
                    "Stored"
                } else {
                    "Available"
                }
            ),
            move |w| {
                {
                    let mut f = c.form.borrow_mut();
                    f.quantity = if f.quantity == STORED {
                        "available"
                    } else {
                        STORED
                    };
                }
                c.form_changed(w);
            },
        );
        let c = self.clone();
        let stop = s["checking"]["on_failure"] != "continue";
        Castle::button(
            w,
            ctl,
            if stop {
                "On failure: Stop"
            } else {
                "On failure: Continue"
            },
            move |w| {
                c.edit(w, |s| {
                    s["checking"]["on_failure"] = json!(if stop { "continue" } else { "stop" });
                    Ok(())
                })
            },
        );
        let c = self.clone();
        Castle::button(w, ctl, "New quantity check", move |w| {
            let cell = c.draft.borrow().selected_cell.clone();
            {
                let mut f = c.form.borrow_mut();
                f.selected = None;
                f.name = DEFAULT_NAME.into();
                f.cell = cell;
                f.record.clear();
            }
            c.form_changed(w);
        });
        for (name, kind) in [
            ("Fact integrity", "fact-chain"),
            ("No duplicates", "once-per-occurrence"),
            ("No unexpected refusals", "no-unexpected-refusals"),
            ("No feedback cycles", "no-rule-cycles"),
        ] {
            let c = self.clone();
            Castle::button(w, ctl, name, move |w| {
                c.form.borrow_mut().selected = None;
                c.edit(w, |s| {
                    let id = free_id(s, "builtin");
                    entry(s, "checks")?.push(json!({"id":id,"predicate":{"kind":kind}}));
                    Ok(())
                });
            });
        }
        let checks = s["checks"].as_array().cloned().unwrap_or_default();
        for (index, check) in checks.iter().enumerate() {
            let row = Castle::row(w, parent);
            let id = check["id"].as_str().unwrap_or("").to_string();
            let enabled = check["options"]["enabled"].as_bool().unwrap_or(true);
            let name = check["options"]["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&id);
            let c = self.clone();
            Castle::button(
                w,
                row,
                if enabled { "Enabled" } else { "Disabled" },
                move |w| {
                    c.edit(w, |s| {
                        let ch = entry(s, "checks")?
                            .get_mut(index)
                            .ok_or("Check no longer exists")?;
                        ch["options"]["enabled"] = json!(!enabled);
                        Ok(())
                    })
                },
            );
            let (c, picked) = (self.clone(), check.clone());
            Castle::button(
                w,
                row,
                &format!("{name} · {}", evaluation_label(check)),
                move |w| {
                    c.form.borrow_mut().take(index, &picked);
                    c.form_changed(w);
                },
            );
            let c = self.clone();
            Castle::button(w, row, "Remove", move |w| {
                c.form.borrow_mut().selected = None;
                c.edit(w, |s| {
                    let list = entry(s, "checks")?;
                    if index < list.len() {
                        list.remove(index);
                    }
                    Ok(())
                });
            });
        }
        if checks
            .iter()
            .all(|c| c["options"]["enabled"].as_bool() == Some(false))
        {
            look::label(
                w,
                parent,
                crate::parts::CAPTION,
                look::INK,
                "No checks enabled: this run will be unverified.",
            );
        }
        let form = self.form.borrow().clone();
        let set = self.draft.borrow().set_name.clone();
        let rows: [[(&str, String, fn(&mut CheckForm, String)); 3]; 3] = [
            [
                ("Name", form.name.clone(), |f, v| f.name = v),
                ("Cell", form.cell.clone(), |f, v| f.cell = v),
                ("Record", form.record.clone(), |f, v| f.record = v),
            ],
            [
                ("Amount", form.amount.clone(), |f, v| f.amount = v),
                ("Unit UID (blank: no unit)", form.unit.clone(), |f, v| {
                    f.unit = v
                }),
                (
                    "Time / events / milliseconds",
                    form.interval.clone(),
                    |f, v| f.interval = v,
                ),
            ],
            [
                ("From (blank: start)", form.from.clone(), |f, v| f.from = v),
                ("Until (blank: end)", form.until.clone(), |f, v| f.until = v),
                ("Saved set", set, |_, _| ()),
            ],
        ];
        for fields in rows {
            let line = Castle::row(w, parent);
            for (label, value, keep) in fields {
                if label == "Saved set" {
                    self.line_editor(
                        w,
                        line,
                        label,
                        FORM_CAPTION,
                        FORM_WIDTH,
                        &value,
                        200,
                        |c, v| c.draft.borrow_mut().set_name = v,
                    );
                } else {
                    self.line_editor(
                        w,
                        line,
                        label,
                        FORM_CAPTION,
                        FORM_WIDTH,
                        &value,
                        200,
                        move |c, v| keep(&mut c.form.borrow_mut(), v),
                    );
                }
            }
        }
        let line = Castle::row(w, parent);
        let c = self.clone();
        Castle::button(
            w,
            line,
            &format!("Compare: {}", variant(form.comparison)),
            move |w| {
                {
                    let mut f = c.form.borrow_mut();
                    let i = COMPARISONS
                        .iter()
                        .position(|v| *v == f.comparison)
                        .unwrap_or(3);
                    f.comparison = COMPARISONS[(i + 1) % COMPARISONS.len()];
                }
                c.form_changed(w);
            },
        );
        let c = self.clone();
        let end = s["end_ms"].clone();
        Castle::button(
            w,
            line,
            &format!("Evaluate: {}", debug_evaluation(&form.evaluation)),
            move |w| {
                {
                    let mut f = c.form.borrow_mut();
                    f.evaluation = match f.evaluation["kind"].as_str().unwrap_or("default") {
                        "default" | "end" => json!({"kind":"at","at_ms":end}),
                        "at" => json!({"kind":"every-change"}),
                        "every-change" => json!({"kind":"every-events","every":1}),
                        "every-events" => json!({"kind":"every-duration","millis":1000}),
                        _ => json!({"kind":"end"}),
                    };
                    f.interval = interval_of(&f.evaluation);
                }
                c.form_changed(w);
            },
        );
        let c = self.clone();
        Castle::button(w, line, "Apply check", move |w| {
            let form = c.form.borrow().clone();
            let mut placed = None;
            let applied = c.apply(w, |s| {
                let check = form.definition(s, &c.types)?;
                let list = entry(s, "checks")?;
                match form.selected {
                    Some(i) => *list.get_mut(i).ok_or("Check changed; select it again")? = check,
                    None => {
                        placed = Some(list.len());
                        list.push(check);
                    }
                }
                Ok(())
            });
            if applied && placed.is_some() {
                c.form.borrow_mut().selected = placed;
            }
        });
        for (label, op) in [
            ("Save set", Op::SaveChecks),
            ("Load set", Op::LoadChecks),
            ("List sets", Op::ListChecks),
            ("Search with these checks", Op::SearchSelected),
        ] {
            let c = self.clone();
            Castle::button(w, line, label, move |w| c.issue(w, op));
        }
        look::label(
            w,
            parent,
            look::STATUS,
            look::INK,
            "Every change checks committed states. Event and time intervals are sampled. Times use UTC dates, timestamps or milliseconds.",
        );
    }
    /// The checks form's choices changed: its section is built again.
    fn form_changed(&self, w: &mut World) {
        let next = w.peek(self.form_rev).unwrap_or_default().wrapping_add(1);
        w.set(self.form_rev, next);
    }
    fn transfers(self: &Rc<Self>, w: &mut World, parent: NodeIdx, s: &Value) {
        let pending = self
            .draft
            .borrow()
            .assumptions
            .first()
            .cloned()
            .unwrap_or_default();
        for input in s["inputs"].as_array().into_iter().flatten().filter(|i| {
            matches!(
                i["event"]["kind"].as_str(),
                Some("assume-transfer" | "assume-loan")
            )
        }) {
            self.edit_transfer(w, parent, s, input);
            let id = input["id"].clone();
            let c = self.clone();
            look::label(
                w,
                parent,
                crate::parts::CAPTION,
                look::INK,
                &format!("{} · {}", input["cell"], input["event"]),
            );
            Castle::button(w, parent, "Remove assumption", move |w| {
                c.edit(w, |s| {
                    entry(s, "inputs")?.retain(|v| v["id"] != id);
                    Ok(())
                })
            });
        }
        let get = |key: &str, default: &'static str| pending[key].as_str().unwrap_or(default);
        let fields = [
            ("Assumption title", get("title", "Transfer assumption")),
            ("Person", get("person", "")),
            ("Local Record", get("record", "")),
            ("Quantity", get("amount", "1")),
            ("Unit", get("unit", "")),
            ("Hours after start", get("hours", "24")),
            (
                "Direction",
                if pending["incoming"] == true {
                    "incoming"
                } else {
                    "outgoing"
                },
            ),
            ("Loan due (UTC)", ""),
            ("Loan returned quantity", ""),
        ]
        .map(|(n, v)| self.field(w, parent, n, v, 4096));
        let c = self.clone();
        Castle::button(w, parent, "Add assumption", move |w| {
            let [
                title,
                person,
                record,
                amount,
                unit,
                hours,
                direction,
                due,
                returned,
            ] = fields.map(|f| look::field_text(w, f));
            let cell = c.draft.borrow().selected_cell.clone();
            let accepted=c.apply(w,|s|{
                let h=hours.parse::<f64>().map_err(|_|"Enter hours from the start")?;
                if !(0.0..=24.0*365000.0).contains(&h){return Err("Choose hours within the simulation".into())}
                let at=s["start_ms"].as_i64().and_then(|v|v.checked_add((h*3_600_000.).round() as i64)).ok_or("Invalid start")?;
                let key=(c.types.uid)("assume");let event=if pending["loan"].is_object(){
                    let mut loan=pending["loan"].clone();loan["until"]=json!((!due.is_empty()).then_some(due));
                    loan["returned"]=json!(optional(&returned,c.types.decimal)?);json!({"kind":"assume-loan","timing":loan})
                }else{json!({"kind":"assume-transfer","assumption":{"key":key,"title":title,"person":person,"record":record,
                    "quantity":(c.types.decimal)(&amount)?,"unit":(!unit.is_empty()).then_some(unit),"direction":direction,"source":pending["source"]}})};
                entry(s,"inputs")?.push(json!({"id":key,"cell":cell,"at_ms":at,"event":event}));
                Ok(())
            });
            if accepted && c.draft.borrow().assumptions.first() == Some(&pending) {
                c.draft.borrow_mut().assumptions.remove(0);
                c.changed(w);
            }
        });
    }
    fn sharing(self: &Rc<Self>, w: &mut World, parent: NodeIdx, draft: &Value) {
        let answer = self.frozen.borrow().clone().unwrap_or_default();
        let completed = answer
            .completed_scenario
            .as_ref()
            .and_then(|v| serde_json::from_str::<Value>(v).ok());
        let s = completed.as_ref().unwrap_or(draft).clone();
        let selected = w.signal(Vec::<usize>::new());
        let coverage = w.signal(Vec::<usize>::new());
        let preview = w.signal(Option::<(String, String)>::None);
        let discussion = w.signal(Option::<(String, u64)>::None);
        let mut sources = Vec::new();
        for input in s["inputs"].as_array().into_iter().flatten() {
            let reference = &input["event"]["assumption"]["source"];
            if let (Some(transfer), Some(revision)) = (
                reference["transfer"].as_str(),
                reference["revision"].as_u64(),
            ) {
                let key = (transfer.to_owned(), revision);
                if sources.contains(&key) {
                    continue;
                }
                sources.push(key.clone());
                let label = format!("Discussion for {transfer} · revision {revision}");
                Castle::button(w, parent, &label, move |w| {
                    w.set(discussion, Some(key.clone()));
                    w.set(preview, None);
                });
            }
        }
        look::status(w, parent, "Selected discussion", move |w| {
            w.get(discussion)
                .map(|(id, r)| format!("{id} · revision {r}").into())
                .unwrap_or_else(|| "Select a discussion or a public assumption".into())
        });
        for (items, values, label) in [
            (
                selected,
                s["inputs"].as_array().cloned().unwrap_or_default(),
                "Assumption",
            ),
            (coverage, answer.coverage.clone(), "Check result"),
        ] {
            for (index, value) in values.into_iter().enumerate() {
                if label == "Assumption"
                    && (value["event"]["kind"] != "assume-transfer"
                        || !value["event"]["assumption"]["source"].is_object())
                {
                    continue;
                }
                let name = format!(
                    "{label} {} · {}",
                    index + 1,
                    value
                        .pointer("/event/assumption/title")
                        .or_else(|| value.get("check"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                );
                w.effect(move |w| {
                    let entries = w.get(items);
                    let on = entries.contains(&index);
                    Castle::button(
                        w,
                        parent,
                        &format!("{} {name}", if on { "✓" } else { "○" }),
                        move |w| {
                            let mut indices = w.get(items);
                            if on {
                                indices.retain(|&v| v != index);
                            } else {
                                indices.push(index);
                            }
                            w.set(items, indices);
                            w.set(preview, None);
                        },
                    );
                });
            }
        }
        let c = self.clone();
        Castle::button(w, parent, "Preview shared information", move |w| {
            let build = || -> Result<(String, String), String> {
                let mut assumptions = vec![];
                let mut binding = None;
                let mut revision_binding = w.peek(discussion).flatten();
                for i in w.peek(selected).unwrap_or_default() {
                    let input = &s["inputs"][i];
                    let a = &input["event"]["assumption"];
                    let owner = (input["cell"].clone(), a["person"].clone());
                    if binding.as_ref().is_some_and(|b| b != &owner) {
                        return Err("Select assumptions for one owner".into());
                    }
                    binding = Some(owner);
                    let src = &a["source"];
                    let key = (
                        src["transfer"]
                            .as_str()
                            .ok_or("Choose an assumption tied to a Transfer")?
                            .to_owned(),
                        src["revision"]
                            .as_u64()
                            .ok_or("Missing Transfer revision")?,
                    );
                    if revision_binding
                        .as_ref()
                        .is_some_and(|choice| choice != &key)
                    {
                        return Err("Choose one Transfer revision for this discussion".into());
                    }
                    revision_binding = Some(key);
                    let after = input["at_ms"]
                        .as_i64()
                        .zip(s["start_ms"].as_i64())
                        .and_then(|(a, b)| a.checked_sub(b))
                        .ok_or("Invalid assumption time")?;
                    assumptions.push(
                        json!({"source":a["source"],"quantity":a["quantity"],"after_ms":after}),
                    );
                }
                let (transfer, revision) =
                    revision_binding.ok_or("Choose a Transfer discussion")?;
                let indices = w.peek(coverage).unwrap_or_default();
                let result = if indices.is_empty() {
                    Value::Null
                } else {
                    let mut result = answer.result.clone().ok_or("Inspect a saved run first")?;
                    let mut checks = vec![];
                    for i in indices {
                        let mut row = answer
                            .coverage
                            .get(i)
                            .ok_or("Check result changed")?
                            .clone();
                        row["check"] = json!(format!("Selected check {}", checks.len() + 1));
                        checks.push(row);
                    }
                    result["selected_coverage"] = json!(checks);
                    result
                };
                let span = s["end_ms"]
                    .as_i64()
                    .zip(s["start_ms"].as_i64())
                    .and_then(|(a, b)| a.checked_sub(b))
                    .ok_or("Invalid duration")?;
                let share = json!({"kind":"transfer-simulation","id":(c.types.uid)("shared-simulation"),"transfer":transfer,"revision":revision,
                    "source_at_ms":s["start_ms"],"duration_ms":span,"assumptions":assumptions,"result":result});
                Ok((transfer, (c.types.share)(&share)?))
            };
            match build() {
                Ok(v) => w.set(preview, Some(v)),
                Err(e) => w.set(c.note, e.into()),
            }
        });
        w.effect(move |w| {
            if let Some((uid, body)) = w.get(preview) {
                look::paragraph(w, parent, crate::parts::CAPTION, look::INK, &body);
                Castle::button(w, parent, "Open Transfer discussion draft", move |w| {
                    if let Some(open) = w.ext::<lince_component_hosts::SimulationDiscussion>() {
                        (open.0)(w, uid.clone(), body.clone());
                    }
                });
            }
        });
    }
}
