//! Build private trials against an immutable branch or a captured scene.
//! Keep the original request with its review. Chaining another operation
//! must replay the earlier steps, never substitute a trial as opening stock.
use super::*;
use lince_laboratory::geist::site::project;
use std::collections::BTreeSet;
mod review;
mod forms;
mod generation;

#[derive(PartialEq)]
struct Sent {
    generation: u64,
    started: std::time::Instant,
    branch: String,
    input: Option<Value>,
}

#[derive(PartialEq)]
struct Review {
    sent: Arc<Sent>,
    reply: Arc<Value>,
    ready: std::time::Duration,
}

impl Review {
    fn world(&self) -> Result<&Value, String> {
        let state = &self.reply["state"]["world"];
        if state.is_object() {
            Ok(state)
        } else {
            self.reply
                .get("world")
                .filter(|v| v.is_object())
                .ok_or_else(|| "Open a project or start a new one.".into())
        }
    }

    fn request(&self) -> Result<Value, String> {
        if let Some(input) = &self.sent.input {
            return Ok(input.clone());
        }
        if self.reply["steps"].is_array() {
            return Ok((*self.reply).clone());
        }
        if self.reply["candidate"].is_string() {
            return Err(
                "Keep this continuation or reopen the current branch before adding steps.".into(),
            );
        }
        Ok(json!({"version":1,"world":self.world()?,"steps":[]}))
    }

    fn receipt(&self) -> Option<&Value> {
        self.reply["state"]["receipts"].as_array()?.last()
    }
}

#[derive(Clone, Copy)]
struct Site {
    e: Editor,
    branch: NodeIdx,
    part: NodeIdx,
    lot: NodeIdx,
    camera: NodeIdx,
    subject: NodeIdx,
    offset: Signal<usize>,
    progress: Signal<usize>,
    sent: Signal<Option<Arc<Sent>>>,
    reviewed: Signal<Option<Arc<Review>>>,
}

fn note(w: &mut World, p: NodeIdx, text: &str) {
    look::paragraph(w, p, look::SMALL, look::MUTED, text);
}

fn number(w: &World, f: NodeIdx) -> Result<u64, String> {
    look::field_text(w, f)
        .trim()
        .parse()
        .map_err(|_| "Enter a whole number for the selected ID, count or revision.".into())
}

fn filled(w: &World, f: NodeIdx) -> Result<String, String> {
    let name = look::field_text(w, f).trim().to_owned();
    if name.is_empty() {
        Err("Enter a name for the selection.".into())
    } else {
        Ok(name)
    }
}

fn lookup<'a>(v: &'a Value, id: u64) -> Result<&'a Value, String> {
    v.get(id.to_string())
        .ok_or_else(|| format!("Select an available ID. {id} is missing."))
}

fn evidence(w: &World, field: NodeIdx) -> Result<Value, String> {
    let text = look::field_text(w, field);
    let hex = text.trim();
    let bytes = if hex.len() == 64 && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        (0..64)
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| err.to_string())?
    } else {
        serde_json::from_str::<Vec<u8>>(hex)
            .map_err(|_| "Supply an independent evidence digest as 64 hex digits or 32 bytes.")?
    };
    if bytes.len() != 32 || bytes.iter().all(|v| *v == 0) {
        return Err("An independent, nonempty evidence digest is required.".into());
    }
    Ok(json!(bytes))
}

fn append(input: &mut Value, operation: Value) -> Result<(), String> {
    let steps = input["steps"]
        .as_array_mut()
        .ok_or("Missing operation list")?;
    if steps.len() >= 256 {
        return Err("Keep this project and continue on the saved branch.".into());
    }
    let mut leaves = BTreeSet::new();
    for step in steps.iter() {
        leaves.insert(step["id"].as_u64().ok_or("Missing step identity")?);
    }
    let id = leaves
        .last()
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("Step numbers exhausted")?;
    for step in steps.iter() {
        for earlier in step["after"].as_array().ok_or("Missing dependencies")? {
            leaves.remove(&earlier.as_u64().ok_or("Invalid dependency")?);
        }
    }
    steps.push(json!({"id":id,"after":leaves,"operation":operation}));
    Ok(())
}

fn last_operation<'a>(input: &'a mut Value, review: &Review) -> Result<&'a mut Value, String> {
    let id = review.receipt().ok_or("Try a plan first.")?["step"]
        .as_u64()
        .ok_or("Missing reviewed step")?;
    input["steps"]
        .as_array_mut()
        .and_then(|steps| steps.iter_mut().find(|s| s["id"].as_u64() == Some(id)))
        .and_then(|s| s.get_mut("operation"))
        .ok_or_else(|| "Try the editable plan to choose an alternative.".into())
}

impl Site {
    fn button(
        self,
        w: &mut World,
        p: NodeIdx,
        label: &str,
        run: impl Fn(&mut World) -> Result<(), String> + 'static,
    ) {
        look::button(w, p, label, move |w| {
            if let Err(err) = run(w) {
                self.e.say(w, err);
            }
        });
    }

    fn current(self, w: &World) -> Result<Arc<Review>, String> {
        let r = w
            .peek(self.reviewed)
            .flatten()
            .ok_or("Start a project or open a branch first.")?;
        if r.sent.branch != filled(w, self.branch)? {
            return Err("The branch changed. Open it before editing.".into());
        }
        Ok(r)
    }

    fn submit(self, w: &mut World, request: Value, input: Option<Value>) -> Result<(), String> {
        let branch = filled(w, self.branch)?;
        let started = std::time::Instant::now();
        w.set(self.e.reply, Arc::new(Value::Null));
        self.e.send(w, request)?;
        let generation = w.peek(self.e.generation).ok_or("Editor closed")?;
        w.set(
            self.sent,
            Some(Arc::new(Sent {
                generation,
                started,
                branch,
                input,
            })),
        );
        Ok(())
    }

    fn send(self, w: &mut World, operation: Value) -> Result<(), String> {
        let input = operation.get("input").cloned();
        let request = json!({"do":"site","branch":filled(w,self.branch)?,"operation":operation});
        self.submit(w, request, input)
    }

    fn trial(self, w: &mut World, input: Value) -> Result<(), String> {
        let branch = filled(w, self.branch)?;
        let reviewed = w.peek(self.reviewed).flatten();
        let head = reviewed.as_ref().filter(|r| r.sent.branch == branch)
            .and_then(|r| r.reply.get("head").or_else(|| r.reply.get("parent")))
            .filter(|v| v.is_array());
        let request = json!({"do":"site","branch":branch,
            "operation":{"do":"preview","head":head,"input":input}});
        self.submit(w, request, Some(input))
    }

    fn add(self, w: &mut World, operation: Value) -> Result<(), String> {
        let mut request = self.current(w)?.request()?;
        append(&mut request, operation)?;
        self.trial(w, request)
    }

    fn select(self, w: &mut World, choice: &Value) -> Result<(), String> {
        let review = self.current(w)?;
        let mut request = review.request()?;
        let receipt = review.receipt().ok_or("Try a plan first.")?;
        let op = if let Some(source) = receipt["outcome"]["Ranked"]["step"].as_u64() {
            let steps = request["steps"].as_array_mut().ok_or("Open the editable plan first")?;
            let id = receipt["step"].as_u64().ok_or("Missing ranking identity")?;
            if steps.iter().any(|s| s["after"].as_array().is_some_and(|ids| ids.contains(&json!(id)))) {
                return Err("Try the choice before adding more dependent steps.".into());
            }
            steps.retain(|s| s["id"].as_u64() != Some(id));
            steps.iter_mut().find(|s| s["id"].as_u64() == Some(source))
                .and_then(|s| s.get_mut("operation")).ok_or("Open the editable planning step")?
        } else {
            last_operation(&mut request, &review)?
        };
        for path in ["/Plan", "/PlanFromParts/brief", "/Build", "/Replan", "/CompareSite"] {
            if let Some(task) = op.pointer_mut(path).filter(|v| v.is_object()) {
                task["select"] = choice.clone();
                return self.trial(w, request);
            }
        }
        Err("Preview a layout or a site comparison first.".into())
    }

    fn adoption(self, w: &mut World, undo: bool) -> Result<(), String> {
        let r = self.current(w)?;
        if w.peek(self.e.generation) != Some(r.sent.generation) {
            return Err("Refresh the branch or the trial before confirming.".into());
        }
        let ticket = Pid::generate().ulid();
        let operation = if undo {
            let head = r
                .reply
                .get("head")
                .filter(|v| v.is_array())
                .ok_or("Open the saved branch before undo.")?;
            json!({"do":"undo","head":head,"ticket":ticket})
        } else {
            let candidate = r.reply["candidate"]
                .as_str()
                .filter(|_| r.reply["state"].is_object())
                .ok_or("Try a plan before keeping it.")?;
            if r.reply["frame_replay"] == true {
                let replay = r.sent.input.as_ref().ok_or("Replay the original capture first.")?;
                json!({"do":"keep","candidate":candidate,"ticket":ticket,"parent":r.reply["parent"],"replay":replay})
            } else {
                json!({"do":"keep","candidate":candidate,"ticket":ticket})
            }
        };
        self.send(w, operation)
    }
}

pub(super) fn site(w: &mut World, p: NodeIdx, e: Editor) {
    note(
        w,
        p,
        "Use a new branch name for a new project. Each edit previews the steps together. Inspect the result before Keep. To publish into a document, use Editable scene and Use site trial.",
    );
    let branch = input(w, p, "Private branch", "alternative");
    let start = look::wrap_row(w, p);
    let state = look::column(w, p, 4.);
    let s = Site {
        e,
        branch,
        part: input(w, p, "Part ID", "1"),
        lot: input(w, p, "Stock lot ID", "1"),
        camera: input(w, p, "Camera or survey stream", "survey"),
        subject: input(w, p, "Observed subject ID", ""),
        offset: w.signal(0usize),
        progress: w.signal(usize::MAX),
        sent: w.signal(None::<Arc<Sent>>),
        reviewed: w.signal(None::<Arc<Review>>),
    };
    // The editor is shared by all tools. An unrelated read or a late worker
    // must never replace this panel's source, selection or confirmation.
    w.effect(move |w| {
        let Some(sent) = w.get(s.sent) else { return };
        let reply = w.get(e.reply);
        if w.get(e.generation) == sent.generation && reply.is_object() {
            w.set(s.offset, 0);
            w.set(s.progress, usize::MAX);
            let ready = sent.started.elapsed();
            w.set(s.reviewed, Some(Arc::new(Review { sent, reply, ready })));
        }
    });
    s.button(w, start, "Open branch", move |w| {
        s.send(w, json!({"do":"inspect"}))
    });
    s.button(w, start, "Sample plan", move |w| {
        s.send(w, json!({"do":"example"}))
    });
    s.button(w, start, "Keep", move |w| s.adoption(w, false));
    s.button(w, start, "Undo", move |w| s.adoption(w, true));
    w.effect(move |w| {
        if let Some(review) = w.get(s.reviewed) {
            summary(w, state, s, &review);
        }
    });
    let inspect = look::wrap_row(w, p);
    s.button(w, inspect, "Inspect part", move |w| {
        let id = number(w, s.part)?;
        s.add(w, json!({"InspectPart":{"part":id}}))
    });
    s.button(w, inspect, "Inspect lot", move |w| {
        let id = number(w, s.lot)?;
        s.add(w, json!({"InspectLot":{"lot":id}}))
    });
    s.button(w, inspect, "Audit", move |w| s.add(w, json!("Audit")));
    accordion(
        w, p, "geist-site-page", "Read a saved selection",
        move |w, p| review::pages(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-new",
        "New project or scene selection",
        move |w, p| start_project(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-shape",
        "Parts and placement",
        move |w, p| parts(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-generation",
        "Preview a placement recipe",
        move |w, p| generation::form(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-capture",
        "Observations, masks and ground",
        move |w, p| survey(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-stock",
        "Weighing and stock transfers",
        move |w, p| stock(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-cut",
        "Layouts and cut schedules",
        move |w, p| planning(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-trial",
        "Compare on this site",
        move |w, p| experiment(w, p, s),
    );
    accordion(
        w, p, "geist-site-build", "Timber study and model ranking",
        move |w, p| review::study(w, p, s),
    );
    accordion(
        w,
        p,
        "geist-site-source",
        "Edit plan and operations",
        move |w, p| advanced(w, p, s),
    );
}

fn summary(w: &mut World, p: NodeIdx, s: Site, r: &Review) {
    let Ok(scene) = r.world() else {
        note(
            w,
            p,
            if r.reply["head"].is_array() {
                "Branch updated. Open it to continue."
            } else {
                "This branch has no saved project."
            },
        );
        return;
    };
    let n = |v: &Value| v.as_object().map_or(0, |m| m.len());
    let stage = if r.reply["candidate"].is_string() {
        "Private preview"
    } else if r.reply["steps"].is_array() {
        "Sample"
    } else {
        "Source"
    };
    look::paragraph(
        w,
        p,
        look::BODY,
        look::INK,
        &format!(
            "{stage} · {} · {} parts · {} streams · {} lots",
            r.sent.branch,
            n(&scene["parts"]),
            n(&scene["observations"]),
            n(&scene["ledger"]["book"]["lots"])
        ),
    );
    note(
        w,
        p,
        &format!(
            "{} · {} · revision {}",
            scene["owner"].as_str().unwrap_or_default(),
            scene["frame"].as_str().unwrap_or_default(),
            scene["revision"]
        ),
    );
    let offset = w.get(s.offset);
    let total = n(&scene["parts"])
        .max(n(&scene["ledger"]["book"]["lots"]))
        .max(
            scene["observations"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, v)| n(&v["tracks"]))
                .sum::<usize>(),
        );
    if total > 8 {
        let row = look::wrap_row(w, p);
        look::button(w, row, "Previous items", move |w| {
            w.set(s.offset, offset.saturating_sub(8));
        });
        note(
            w,
            row,
            &format!("Page {} of {}", offset / 8 + 1, total.div_ceil(8)),
        );
        look::button(w, row, "Next items", move |w| {
            if offset + 8 < total {
                w.set(s.offset, offset + 8);
            }
        });
    }
    let row = look::wrap_row(w, p);
    for (id, part) in scene["parts"]
        .as_object()
        .into_iter()
        .flatten()
        .skip(offset)
        .take(8)
    {
        let title = format!("#{} {}", id, part["name"].as_str().unwrap_or_default());
        let id = id.clone();
        let lot = part["stock"]["lot"].as_u64();
        look::button(w, row, &title, move |w| {
            w.set_field_text(s.part, &id);
            if let Some(lot) = lot {
                w.set_field_text(s.lot, &lot.to_string());
            }
        });
    }
    let row = look::wrap_row(w, p);
    for (id, lot) in scene["ledger"]["book"]["lots"]
        .as_object()
        .into_iter()
        .flatten()
        .skip(offset)
        .take(8)
    {
        let status = if n(&lot["grams"]) > 0 { "Lot" } else { "Spent" };
        let title = format!(
            "{status} {} · {}",
            id,
            lot["name"].as_str().unwrap_or_default()
        );
        let id = id.clone();
        look::button(w, row, &title, move |w| w.set_field_text(s.lot, &id));
    }
    let row = look::wrap_row(w, p);
    for (camera, id, t) in scene["observations"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(camera, layer)| {
            layer["tracks"]
                .as_object()
                .into_iter()
                .flatten()
                .map(move |(id, t)| (camera, id, t))
        })
        .skip(offset)
        .take(8)
    {
        let visibility = if t["visible"] == true {
            ""
        } else {
            " · unseen"
        };
        let title = format!(
            "{} · #{} {}{}",
            camera,
            id,
            t["name"].as_str().unwrap_or_default(),
            visibility
        );
        let (camera, id) = (camera.clone(), id.clone());
        look::button(w, row, &title, move |w| {
            w.set_field_text(s.camera, &camera);
            w.set_field_text(s.subject, &id);
        });
    }
    let Some(receipt) = r.receipt() else { return };
    let outcome = &receipt["outcome"];
    if let Some(proposal) = outcome.get("Generated") {
        generation::summary(w, p, s, r, proposal);
    }
    review::summary(w, p, s, r, outcome);
    if let Some(part) = outcome.get("Inspected") {
        note(
            w,
            p,
            &format!(
                "Part {} · revision {} · lot {} · mass {} g · standard weight {} N · inertia {} kg m²",
                part["part"], part["revision"], part["stock"]["lot"], part["mass_g"],
                part["standard_weight_n"], part["inertia_kg_m2"]
            ),
        );
        if let Some(evidence) = part.get("source").filter(|v| v.is_object()) {
            note(
                w,
                p,
                &format!(
                    "{} · {} · visible {} · masked {}",
                    evidence["camera"].as_str().unwrap_or_default(),
                    evidence["fidelity"].as_str().unwrap_or_default(),
                    evidence["visible"],
                    evidence["masked"]
                ),
            );
        }
        for question in part["questions"].as_array().into_iter().flatten().take(4) {
            note(w, p, question.as_str().unwrap_or_default());
        }
    }
    if let Some(audit) = outcome.get("Audit").and_then(Value::as_object) {
        for (key, balance) in audit.iter().take(8) {
            note(
                w,
                p,
                &format!(
                    "{key} · {} g opening · {} g closing · {} g reserved",
                    balance["opening_g"], balance["closing_g"], balance["reserved_g"]
                ),
            );
        }
    }
    if let Some(survey) = outcome.get("Surveyed") {
        note(
            w,
            p,
            &format!(
                "Grid {} · {} samples · uncertainty {} m",
                scene["terrain"]["size"], survey["samples"], survey["sigma_m"]
            ),
        );
    }
    if let Some(flow) = outcome.get("Upstream") {
        if let Some(area) = flow["area_m2"].as_f64() {
            note(
                w,
                p,
                &format!("Outlet {} drains {area:.3} m².", flow["outlet"]),
            );
        } else {
            note(
                w,
                p,
                "The upstream trace is incomplete. The drainage area remains unknown.",
            );
        }
    }
    if let Some(change) = outcome.get("Terrain") {
        note(
            w,
            p,
            &format!(
                "Cut {} g · fill {} g · pile {} g · {} supports for review",
                change["bank_g"],
                change["fill_g"],
                change["pile_g"],
                change["support_review"].as_array().map_or(0, Vec::len)
            ),
        );
    }
    if let Some(history) = outcome.get("Traced") {
        note(
            w,
            p,
            &format!(
                "Lot {} · ledger revision {} · {} contributing sources · {} destinations",
                history["lot"],
                history["ledger_revision"],
                history["origins"].as_array().map_or(0, Vec::len),
                history["destinations"].as_array().map_or(0, Vec::len)
            ),
        );
        let row = look::wrap_row(w, p);
        for (id, record) in history["records"]
            .as_object()
            .into_iter()
            .flatten()
            .skip(offset)
            .take(8)
        {
            let grams = record["available_g"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
                .filter_map(Value::as_u64)
                .map(u128::from)
                .sum::<u128>();
            let title = format!("#{} · {grams} g free", id);
            let id = id.clone();
            let part = record["installed"][0].as_u64();
            look::button(w, row, &title, move |w| {
                w.set_field_text(s.lot, &id);
                if let Some(part) = part {
                    w.set_field_text(s.part, &part.to_string());
                }
            });
        }
    }
    for question in outcome["Observed"]["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .take(4)
    {
        note(w, p, question.as_str().unwrap_or_default());
    }
    if let Some(trial) = outcome.get("ComparedSite") {
        let ordinary = if trial["report"]["ordinary"]["feasible"] == true {
            "meets the goals"
        } else {
            "misses a goal"
        };
        note(
            w,
            p,
            &format!("Ordinary behavior {ordinary}. Only feasible changes have an offer."),
        );
        for branch in trial["report"]["comparisons"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
        {
            note(
                w,
                p,
                &format!(
                    "{}{} · {} · effort {}",
                    branch["name"].as_str().unwrap_or_default(),
                    if branch["withdrew_at"].is_number() {
                        " after release"
                    } else {
                        ""
                    },
                    if branch["feasible"] == true {
                        "passes"
                    } else {
                        "fails"
                    },
                    branch["intervention"]
                ),
            );
        }
    }
    for why in outcome["Plan"]["rejected"]
        .as_array()
        .into_iter()
        .flatten()
        .take(3)
    {
        note(w, p, why.as_str().unwrap_or_default());
    }
    for (group, key) in [
        ("Plan", "candidates"),
        ("ComparedSite", "offers"),
        ("Construction", "alternatives"),
    ] {
        let Some(items) = outcome[group][key].as_array() else {
            continue;
        };
        if outcome[group]["installed"].is_array() || outcome[group]["selected"].is_object() {
            note(
                w,
                p,
                "The selected change is in this preview. Check the result before keeping it.",
            );
            if let Some(selected) = items
                .iter()
                .find(|v| v["choice"] == outcome[group]["installed"])
            {
                let remove = &selected["edit"]["remove"];
                if let Some(ids) = remove.as_object().filter(|ids| !ids.is_empty()) {
                    let examples = ids.keys().take(8).cloned().collect::<Vec<_>>().join(", ");
                    note(
                        w,
                        p,
                        &format!(
                            "{} placements will be replaced or removed. Review part IDs {examples} and the full edit below.",
                            ids.len()
                        ),
                    );
                }
                if let Some(cuts) = selected["cuts"].as_array() {
                    note(
                        w,
                        p,
                        &format!(
                            "{} cuts · {} g residue · {} m rise",
                            cuts.len(),
                            selected["residue_g"],
                            selected["rise_m"]
                        ),
                    );
                }
            }
            continue;
        }
        if r.sent.input.is_none() {
            continue;
        }
        let row = look::wrap_row(w, p);
        for (i, item) in items.iter().enumerate() {
            let title = match group {
                "Plan" => format!(
                    "{} · cell {} · {} g residue",
                    i + 1,
                    item["cell"],
                    item["residue_g"]
                ),
                "ComparedSite" => {
                    let k = item["branch"].as_u64().unwrap_or_default() as usize;
                    let b = &outcome[group]["report"]["comparisons"][k];
                    format!(
                        "Try {}{}",
                        b["name"].as_str().unwrap_or_default(),
                        if b["withdrew_at"].is_number() {
                            " after release"
                        } else {
                            ""
                        }
                    )
                }
                _ => format!("Try {}", item["name"].as_str().unwrap_or_default()),
            };
            let choice = item["choice"].clone();
            s.button(w, row, &title, move |w| s.select(w, &choice));
        }
    }
}

fn start_project(w: &mut World, p: NodeIdx, s: Site) {
    let frame = input(w, p, "Survey frame and datum", "east north up metres");
    let grant = input(w, p, "Grant epoch", "1");
    s.button(w, p, "New project", move |w| {
        let world =
            project::World::empty(filled(w, s.branch)?, filled(w, frame)?, number(w, grant)?);
        s.trial(
            w,
            json!(project::Request::new(
                world,
                vec![project::Operation::Audit]
            )),
        )
    });
    let bounds = input(
        w,
        p,
        "Native selection bounds in metres",
        "[[-10,-10,-10],[10,10,10]]",
    );
    let proxy = input(w, p, "Fallback dimensions in metres", "[1,1,1]");
    note(
        w,
        p,
        "Read the selected volume from the private design or the saved Workspace. Check the source dimensions. Keep these same bounds and proxy dimensions for native review.",
    );
    let row = look::wrap_row(w, p);
    for (name, workspace) in [("Capture design", false), ("Capture Workspace", true)] {
        s.button(w,row,name,move |w|{
            let request=json!({"do":"read","call":{"owner":"design","member":"capture","version":1,
                "subject":filled(w,s.branch)?,"args":{"workspace":workspace,"bounds":parse(w,bounds)?,"proxy_m":parse(w,proxy)?}}});
            s.submit(w,request,None)
        });
    }
}

fn parts(w: &mut World, p: NodeIdx, s: Site) {
    let name = input(w, p, "Part name", "New part");
    let centre = input(
        w,
        p,
        "Centre [east, north, elevation] in metres",
        "[0,0,0.5]",
    );
    let size = input(w, p, "Dimensions in metres", "[1,1,1]");
    let parent = input(w, p, "Parent part ID or null", "null");
    let row = look::wrap_row(w, p);
    s.button(w, row, "Load part", move |w| {
        let r = s.current(w)?;
        let part = lookup(&r.world()?["parts"], number(w, s.part)?)?;
        w.set_field_text(name, part["name"].as_str().unwrap_or_default());
        for (f, key) in [(centre, "centre_m"), (size, "extent_m"), (parent, "parent")] {
            put(w, f, &part[key]);
        }
        if !part["stock"].is_null() {
            put(w, s.lot, &part["stock"]["lot"]);
        }
        Ok(())
    });
    for (button, update) in [("Place part", false), ("Revise part", true)] {
        s.button(w, row, button, move |w| {
            let id = number(w, s.part)?;
            let r = s.current(w)?;
            let (remove, mut part) = if update {
                let prior = lookup(&r.world()?["parts"], id)?;
                let revision = prior["revision"].as_u64().ok_or("Missing part revision")?;
                let mut next = prior.clone();
                next["revision"] = json!(revision.checked_add(1).ok_or("Part revision exhausted")?);
                (json!({(id.to_string()):revision}), next)
            } else {
                (
                    json!({}),
                    json!(project::Part::proxy(id, "New part", [0.; 3], [1.; 3])),
                )
            };
            part["name"] = json!(filled(w, name)?);
            part["centre_m"] = parse(w, centre)?;
            part["extent_m"] = parse(w, size)?;
            part["parent"] = parse(w, parent)?;
            s.add(w, json!({"Edit":{"remove":remove,"put":[part]}}))
        });
    }
}

#[derive(Clone, Copy)]
struct Capture {
    source: NodeIdx,
    masks: NodeIdx,
    clock: NodeIdx,
    now: NodeIdx,
    age: NodeIdx,
    radius: NodeIdx,
}

impl Capture {
    fn observation(self, w: &World, s: Site, ground: bool) -> Result<Value, String> {
        let r = s.current(w)?;
        let mut pin = parse(w, self.clock)?;
        if !pin.is_object() {
            return Err("Supply the source calibration, clock and coverage.".into());
        }
        let mut data = parse(w, self.source)?;
        let masks = parse(w, self.masks)?;
        if !ground
            && !masks
                .as_array()
                .ok_or("Supply a list of masks.")?
                .is_empty()
        {
            data = json!({"Masked":{"source":data,"masks":masks}});
        }
        let source: project::Source = serde_json::from_value(data).map_err(|e| e.to_string())?;
        pin["camera"] = json!(filled(w, s.camera)?);
        pin["grant"] = r.world()?["grant_epoch"].clone();
        pin["digest"] = json!(source.fingerprint()?);
        Ok(
            json!({"source":source,"pin":pin,"now_ns":number(w,self.now)?,"max_age_ns":number(w,self.age)?,
            "match_radius_m":parse(w,self.radius)?}),
        )
    }
}

fn survey(w: &mut World, p: NodeIdx, s: Site) {
    note(
        w,
        p,
        "Use calibrated coordinates in the project frame. Replace the example clock and coverage with the actual capture. A cloud point needs a stable positive primitive ID and at_m. For appearance-only splats set appearance_only to true.",
    );
    let capture = Capture {
        source: input(
            w,
            p,
            "Observation source",
            r#"{"Cloud":{"samples":[],"voxel_m":0.01,"sigma_m":0.005,"appearance_only":false}}"#,
        ),
        masks: input(w, p, "Optional cloud or depth memberships", "[]"),
        clock: input(
            w,
            p,
            "Source clock, calibration and coverage",
            r#"{"domain":"survey","exposure_ns":[100,101],"offset_ns":0,"sync_error_ns":0,"received_ns":102,"calibration":1,"coverage_mm":[[0,0],[10000,10000]]}"#,
        ),
        now: input(w, p, "Current synchronized time in ns", "102"),
        age: input(w, p, "Maximum age in ns", "20"),
        radius: input(w, p, "Matching radius in metres", "0.2"),
    };
    let primitive = input(w, p, "Point ID", "1");
    let point = input(
        w,
        p,
        "Registered [east, north, elevation] in metres",
        "[0,0,0]",
    );
    let row = look::wrap_row(w, p);
    s.button(w, row, "Add measured point", move |w| {
        let mut source = parse(w, capture.source)?;
        let samples = source
            .pointer_mut("/Cloud/samples")
            .and_then(Value::as_array_mut)
            .ok_or("Choose a point cloud as the observation source.")?;
        let id = number(w, primitive)?;
        if id == 0 || samples.iter().any(|v| v["primitive"].as_u64() == Some(id)) {
            return Err("Use a distinct positive point ID.".into());
        }
        let at: [f64; 3] = serde_json::from_value(parse(w, point)?).map_err(|e| e.to_string())?;
        samples.push(json!({"primitive":id,"at_m":at}));
        copy_editor(w, capture.source, &source)?;
        w.set_field_text(primitive, &id.saturating_add(1).to_string());
        Ok(())
    });
    look::button(w, row, "Depth map template", move |w| {
        put(
            w,
            capture.source,
            &json!({"Depth":{
            "frame":{"size":[2,2],"focal_px":100,"principal_px":[0.5,0.5],
                "axes":[[1,0,0],[0,1,0],[0,0,1]],"centre_m":[0,0,0],
                "depth_mm":[],"selected":null},"voxel_m":0.01,"sigma_m":0.005}}),
        );
        s.e.say(
            w,
            "Supply the measured camera pose, calibration and row-ordered depths in millimetres.",
        );
    });
    let estimator = input(w, p, "Optional class estimator and labels", "null");
    accordion(w,p,"geist-estimator","Use an imported observation model",move|w,p|forms::estimator(w,p,s,estimator));
    let mask_name = input(w, p, "Membership name", "Selected object");
    let members = input(w, p, "Visible primitive IDs", "[]");
    let row = look::wrap_row(w, p);
    s.button(w, row, "Add mask", move |w| {
        let mut list = parse(w, capture.masks)?;
        list.as_array_mut()
            .ok_or("Supply a list of masks.")?
            .push(json!({"name":filled(w,mask_name)?,"primitives":parse(w,members)?}));
        put(w, capture.masks, &list);
        Ok(())
    });
    s.button(w, row, "Review observation", move |w| {
        let obs = capture.observation(w, s, false)?;
        s.add(w, json!({"Observe":obs}))
    });
    s.button(w, row, "Estimate shape", move |w| {
        let mut obs = capture.observation(w, s, false)?;
        let data = json!({"Estimated":{"source":obs["source"],"estimator":parse(w,estimator)?}});
        let source: project::Source = serde_json::from_value(data).map_err(|e| e.to_string())?;
        obs["pin"]["digest"] = json!(source.fingerprint()?);
        obs["source"] = json!(source);
        s.add(w, json!({"Observe":obs}))
    });
    s.button(w,row,"Promote subject",move|w|{
        let r=s.current(w)?;
        let camera=filled(w,s.camera)?;
        let layer=&r.world()?["observations"][&camera];
        let subject=number(w,s.subject)?;
        lookup(&layer["tracks"],subject)?;
        let op=json!({"Promote":{"camera":camera,"capture":layer["pin"]["digest"],"subject":subject,"part":number(w,s.part)?}});
        s.add(w,op)
    });
    s.button(w, row, "Revert subject", move |w| {
        let op = json!({"Revert":{"camera":filled(w,s.camera)?,"subject":number(w,s.subject)?}});
        s.add(w, op)
    });
    let mapping = input(w, p, "First primitive ID → prior subject ID or null", "{}");
    note(
        w,
        p,
        "For an ambiguous capture, list the masks and replace each null with its previous subject ID when known. A null creates a new identity.",
    );
    let row = look::wrap_row(w, p);
    s.button(w, row, "List unresolved masks", move |w| {
        let r = s.current(w)?;
        let regions = r
            .receipt()
            .and_then(|v| v["outcome"]["Observed"]["unresolved"].as_array())
            .ok_or("Review an ambiguous capture first.")?;
        let mut map = json!({});
        for region in regions {
            let key = region["primitives"][0]
                .as_u64()
                .ok_or("No visible primitive")?;
            map[key.to_string()] = Value::Null;
        }
        put(w, mapping, &map);
        Ok(())
    });
    s.button(w,row,"Reconcile capture",move|w|{
        let r=s.current(w)?;
        let mut request=r.request()?;
        let op=last_operation(&mut request,&r)?;
        let incoming=op.get("Observe").ok_or("Review the incoming capture first.")?;
        let camera=incoming["pin"]["camera"].as_str().ok_or("Missing source camera")?;
        let previous=&r.world()?["observations"][camera]["pin"];
        if !previous.is_object(){return Err("Choose a capture with a prior layer.".into());}
        *op=json!({"ReconcileCapture":{"previous":previous,"incoming":incoming,"by_primitive":parse(w,mapping)?}});
        s.trial(w,request)
    });
    note(
        w,
        p,
        "Register a site once. Use the grid's metre origin, cell size and dimensions. A ground sample selection must cover every cell. For a measured raster also supply a report digest and one elevation per cell in row order.",
    );
    let grid = input(
        w,
        p,
        "Terrain grid",
        r#"{"size":[2,2],"cell_m":1,"origin_m":[0,0],"heights_m":[],"protected":[],"drainage":[],"max_extra_drain_cells":0,"max_ponding_m":0.1}"#,
    );
    let report = input(w, p, "Elevation report digest", "");
    let sigma = input(w, p, "Raster uncertainty in metres", "0.01");
    let spread = input(w, p, "Maximum ground spread per cell in metres", "0.05");
    let row = look::wrap_row(w, p);
    for (name, raster) in [("Use measured raster", true), ("Use ground returns", false)] {
        s.button(w,row,name,move|w|{
            let r=s.current(w)?;
            let elevations=if raster {
                json!({"Raster":{"report":evidence(w,report)?,"sigma_m":parse(w,sigma)?}})
            }else{
                if parse(w,capture.masks)?!=json!([]){return Err("Supply ground returns alone and clear the object masks.".into());}
                let mut obs=capture.observation(w,s,true)?;
                obs.as_object_mut().ok_or("Missing source")?.remove("match_radius_m");
                obs["max_spread_m"]=parse(w,spread)?;
                json!({"Ground":obs})
            };
            let op=json!({"SurveyTerrain":{"frame":r.world()?["frame"],"terrain":parse(w,grid)?,"elevations":elevations}});
            s.add(w,op)
        });
    }
    let drainage = input(w, p, "Outlet cell index", "0");
    s.button(w, p, "Trace upstream", move |w| {
        let cell = number(w, drainage)?;
        s.add(w, json!({"Upstream":{"outlet":cell,"slices":32}}))
    });
    note(
        w,
        p,
        "For earthwork, select the bank lot and trace upstream to pin the surface. Supply new cell elevations and adjust the example densities and destinations to the site.",
    );
    let grade = input(
        w,
        p,
        "Cut and fill settings",
        r#"{"to_m":{},"material":"Mineral","density":{"bank_kg_m3":1600,"compacted_kg_m3":1800,"loose_kg_m3":1200},"supplemental":null,"fill_location":1,"pile_location":2,"pile_capacity_m3":2,"holder":1,"transaction":1,"at_s":1}"#,
    );
    s.button(w, p, "Preview earthwork", move |w| {
        let r = s.current(w)?;
        let stamp = r.reply["state"]["receipts"]
            .as_array()
            .and_then(|list| {
                list.iter().rev().find_map(|receipt| {
                    let outcome = &receipt["outcome"];
                    ["/Terrain/terrain", "/Surveyed/opening", "/Upstream/terrain"]
                        .iter()
                        .find_map(|path| outcome.pointer(path))
                })
            })
            .ok_or("Trace upstream on the current surface first.")?;
        let mut change = parse(w, grade)?;
        if !change.is_object() {
            return Err("Supply the terrain edit settings.".into());
        }
        change["bank"] = json!(number(w, s.lot)?);
        change["expected_ledger"] = r.world()?["ledger"]["revision"].clone();
        change["expected_terrain"] = stamp.clone();
        s.add(w, json!({"Terrain":change}))
    });
}

fn stock(w: &mut World, p: NodeIdx, s: Site) {
    note(
        w,
        p,
        "Collect one entry per physical lot. Locations declare custody, capacity and coordinates. Use built-in component names or component/ID with an evidence-backed definition in materials. Open the inventory once after collecting the measurements.",
    );
    let stock = input(
        w,
        p,
        "Opening inventory and model bindings",
        r#"{"inventory":{"branch":1,"geometry":1,"locations":{"1":{"name":"Store","east_north_mm":[0,0],"capacity_g":1000000,"custodian":1}},"materials":{},"items":[],"loose":[]},"bindings":[]}"#,
    );
    let name = input(w, p, "Lot name", "Measured stock");
    let location = input(w, p, "Storage location ID", "1");
    let grams = input(w, p, "Component masses in grams", r#"{"DryWood":1000}"#);
    let error = input(w, p, "Measurement uncertainty in grams", "0");
    let scale = input(w, p, "Independent weighing digest", "");
    accordion(w,p,"geist-stock-form","Storage and component measurements",move|w,p|{
        forms::inventory(w,p,s,stock,location,grams,scale)
    });
    let row = look::wrap_row(w, p);
    s.button(w, row, "Load selected stock", move |w| {
        let r = s.current(w)?;
        let lot = lookup(&r.world()?["ledger"]["book"]["lots"], number(w, s.lot)?)?;
        w.set_field_text(name, lot["name"].as_str().unwrap_or_default());
        for (field, key) in [(location, "at"), (grams, "grams"), (error, "uncertainty_g")] {
            put(w, field, &lot[key]);
        }
        Ok(())
    });
    for (label, mode) in [
        ("Add loose lot", 0),
        ("Weigh selected part", 1),
        ("Reweigh observation", 2),
    ] {
        s.button(w, row, label, move |w| {
            let r = s.current(w)?;
            let scene = r.world()?;
            let mut draft = parse(w, stock)?;
            let id = number(w, s.lot)?;
            let lot = json!({"id":id,"name":filled(w,name)?,"at":number(w,location)?,
                "grams":parse(w,grams)?,"uncertainty_g":number(w,error)?});
            let mut loose = true;
            if mode != 0 {
                let key = number(w, s.part)?;
                let part = lookup(&scene["parts"], key)?;
                let mut item =
                    json!({"part":key,"revision":part["revision"],"evidence":evidence(w,scale)?});
                if let Some(camera) = part["origin"]["Observation"]["camera"].as_str() {
                    if mode == 2 && lookup(&scene["ledger"]["book"]["lots"],id)? != &lot {
                        return Err("Load the selected stock and confirm its independent measurement. Changed quantities require a posting.".into());
                    }
                    item["capture"] = scene["observations"][camera]["pin"]["digest"].clone();
                    item["lot"] = lot.clone();
                    if mode == 2 {
                        return s.add(w, json!({"Reweigh":item}));
                    }
                    draft
                        .pointer_mut("/inventory/items")
                        .and_then(Value::as_array_mut)
                        .ok_or("Supply measured items.")?
                        .push(item);
                    loose = false;
                } else {
                    if mode == 2 {
                        return Err("Select a measured observation after a new capture.".into());
                    }
                    item["lot"] = json!(id);
                    draft
                        .get_mut("bindings")
                        .and_then(Value::as_array_mut)
                        .ok_or("Supply an array of bindings.")?
                        .push(item);
                }
            }
            if loose {
                draft
                    .pointer_mut("/inventory/loose")
                    .and_then(Value::as_array_mut)
                    .ok_or("Supply an array of loose lots.")?
                    .push(lot);
            }
            serde_json::from_value::<project::ModelInventory>(draft.clone())
                .map_err(|e| e.to_string())?;
            put(w, stock, &draft);
            s.e.say(
                w,
                format!(
                    "Lot {id} added to opening balances. Review them before opening the inventory."
                ),
            );
            Ok(())
        });
    }
    s.button(w, p, "Open inventory", move |w| {
        let draft = parse(w, stock)?;
        let op = if draft["bindings"].as_array().is_some_and(|v| !v.is_empty()) {
            json!({"StockModel":draft})
        } else {
            json!({"SurveyInventory":draft["inventory"]})
        };
        s.add(w, op)
    });
    note(
        w,
        p,
        "A whole-lot transfer keeps the lot ID and all of its mass. Reserve it, inspect the held amount, then complete or release the selected transaction. Installed materials require a matching geometry edit.",
    );
    let dest = input(w, p, "Destination location ID", "2");
    let tx = input(w, p, "Transfer transaction ID", "1");
    let at = input(w, p, "Stock clock in seconds", "1");
    let until = input(w, p, "Reservation expires in scenario seconds", "60");
    let row = look::wrap_row(w, p);
    s.button(w,row,"Reserve move",move|w|{
        let r=s.current(w)?;
        let scene=r.world()?;
        let ledger=&scene["ledger"];
        let id=number(w,s.lot)?;
        let change=forms::relocate(scene,id,number(w,dest)?,number(w,tx)?,number(w,until)?)?;
        let op=json!({"Reserve":{"expected":ledger["revision"],"at_s":number(w,at)?,"change":change}});
        s.add(w,op)
    });
    for (name, release) in [("Complete move", false), ("Release hold", true)] {
        s.button(w,row,name,move|w|{
            let r=s.current(w)?;
            let id=number(w,tx)?;
            let change=lookup(&r.world()?["ledger"]["leases"],id)?;
            let selected=number(w,s.lot)?;
            if !change["inputs"].as_array().is_some_and(|ps|ps.iter().any(|p|p["lot"].as_u64()==Some(selected))) {
                return Err("Select the transaction and lot together.".into());
            }
            let op=if release{
                json!({"Release":{"transaction":id,"holder":change["holder"]}})
            }else{
                if change["outputs"][0]["lot"]["id"].as_u64()!=Some(selected)
                    || change["outputs"][0]["lot"]["at"].as_u64()!=Some(number(w,dest)?){
                    return Err("The reserved move has a different lot or destination.".into());
                }
                json!({"Post":{"expected":null,"at_s":number(w,at)?,"change":change,"edit":{"put":[],"remove":{}}}})
            };
            s.add(w,op)
        });
    }
    review::adjustment(w,p,s,scale,at,dest,tx);
}

fn planning(w: &mut World, p: NodeIdx, s: Site) {
    note(
        w,
        p,
        "Edit the footprint in grid cells and the parts in millimetres. Leave candidate_sites empty to search the grid. Inspect a loose lot to pin its exact revision. A donor grants permission to dismantle a specific weighed part if the chosen schedule uses it.",
    );
    let brief = input(
        w,
        p,
        "Drawing, requirements and destinations",
        r#"{"name":"Assembly","footprint":[1,1],"candidate_sites":[],"rotate":true,"elements":[{"id":101,"name":"Member","offset_mm":[0,0,0],"size_mm":[500,50,50],"axis":0,"component":"DryWood","grade":1,"after":[]}],"bed":null,"stock":[],"max_rise_m":0.1,"max_ponding_m":0.1,"max_nodes":10000,"max_alternatives":4,"kerf_mm":3,"trim_mm":5,"holder":1,"destination":1,"residue":1,"at_s":1,"transaction":1,"access_from":null,"carry_g":null,"select":null}"#,
    );
    let donors = input(w, p, "Authorized donor parts", "[]");
    accordion(w,p,"geist-stock-drawing","Edit footprint, members and garden",move|w,p|forms::drawing(w,p,s,brief));
    let axis = input(w, p, "Donor length axis (0, 1 or 2)", "0");
    let section = input(w, p, "Loose billet section in mm", "[50,50]");
    let length = input(w, p, "Loose length in mm", "1000");
    let grade = input(w, p, "Measured grade", "1");
    let allowance = input(w, p, "Length allowance in mm", "0");
    let defects = input(w, p, "Excluded intervals in mm", "[]");
    let row = look::wrap_row(w, p);
    s.button(w,row,"Pin loose stock",move|w|{
        let r=s.current(w)?;
        let id=number(w,s.lot)?;
        let record=lookup(&r.receipt().ok_or("Inspect the selected lot first.")?["outcome"]["Traced"]["records"],id)?;
        if !record["revision"].is_array() || !record["installed"].is_null() {
            return Err("Choose available loose stock or use a weighed part as a donor.".into());
        }
        let mut b=parse(w,brief)?;
        let list=b.get_mut("stock").and_then(Value::as_array_mut).ok_or("Add a stock list to the drawing.")?;
        list.retain(|v| v["lot"].as_u64()!=Some(id));
        list.push(json!({"lot":id,"revision":record["revision"],"section_mm":parse(w,section)?,
            "length_mm":number(w,length)?,"allowance_mm":number(w,allowance)?,"grade":number(w,grade)?,"defects_mm":parse(w,defects)?}));
        put(w,brief,&b);
        s.e.say(w,format!("Lot {id} pinned to its inspected revision."));
        Ok(())
    });
    s.button(w,row,"Offer weighed part",move|w|{
        let r=s.current(w)?;
        let id=number(w,s.part)?;
        let part=lookup(&r.world()?["parts"],id)?;
        if !part["stock"]["lot"].is_number() {return Err("Record the selected part's mass first.".into());}
        let mut d=parse(w,donors)?;
        let rows=d.as_array_mut().ok_or("Use a donor list.")?;
        rows.retain(|v|v["part"].as_u64()!=Some(id));
        rows.push(json!({"part":id,"revision":part["revision"],"axis":number(w,axis)?,
            "allowance_mm":number(w,allowance)?,"grade":number(w,grade)?,"defects_mm":parse(w,defects)?}));
        put(w,donors,&d);
        s.e.say(w,format!("Part {id} offered. Review each proposed removal before keeping a plan."));
        Ok(())
    });
    s.button(w, row, "Preview layouts", move |w| {
        let mut b = parse(w, brief)?;
        if !b.is_object() {
            return Err("Supply a drawing.".into());
        }
        b["select"] = Value::Null;
        let choices = parse(w, donors)?;
        let op = if choices.as_array().ok_or("Use a donor list.")?.is_empty() {
            json!({"Plan":b})
        } else {
            json!({"PlanFromParts":{"brief":b,"donors":choices}})
        };
        s.add(w, op)
    });
}

fn experiment(w: &mut World, p: NodeIdx, s: Site) {
    note(
        w,
        p,
        "Start with a selected position or edit a complete experiment. A field name binds one reading to this site. Each control maps one writable field to an absolute action in the same units. Predictions stay in the trial.",
    );
    let axis = input(w, p, "Position axis (0 east, 1 north, 2 height)", "0");
    let limits = input(w, p, "Allowed position range in metres", "[-100,100]");
    let goal = input(w, p, "Acceptable final range in metres", "[-100,100]");
    let policy = input(w, p, "Rule using the current position x0", "x0 + 0.25");
    let steps = input(w, p, "Intervals", "4");
    let study = input(w, p, "Site experiment, fields and controls", "{}");
    let row = look::wrap_row(w, p);
    s.button(w,row,"Create position trial",move|w|{
        let r=s.current(w)?;
        let id=number(w,s.part)?;
        let i=number(w,axis)?;
        if i>2{return Err("Choose a position axis from 0 to 2.".into());}
        let current=&lookup(&r.world()?["parts"],id)?["centre_m"][i as usize];
        let bounds:[f64;2]=serde_json::from_value(parse(w,limits)?).map_err(|e|e.to_string())?;
        let horizon=number(w,steps)?;
        let trial=json!({
            "program":{"Drawing":{
                "name":"Position trial","assumptions":"The actuator reaches the commanded position at the next interval.",
                "readings":[["position","m",bounds[0],bounds[1],current]],
                "actions":[["move","m",bounds[0],bounds[1],current]],
                "dynamics":"x1","step_ms":100,"horizon":horizon,"release":(horizon>1).then_some(horizon/2),
                "events":[],"targets":[["position",horizon,horizon,parse(w,goal)?]],
                "variants":{"Rule":[{"actor":"Position","read":["position"],"change":["move"],"text":filled(w,policy)?}]}
            }},
            "fields":[{"name":"position","quantity":{"Centre":{"part":id,"axis":i}},"write":bounds}],
            "controls":{"position":"move"},"select":null
        });
        put(w,study,&trial);
        s.e.say(w,"Edit the trial or compare it on the current design.");
        Ok(())
    });
    s.button(w, row, "Compare site", move |w| {
        let mut trial = parse(w, study)?;
        if !trial["program"].is_object() {
            return Err("Create or paste a site experiment first.".into());
        }
        trial["select"] = Value::Null;
        s.add(w, json!({"CompareSite":trial}))
    });
    note(
        w,
        p,
        "For a learned or imported policy, select an artifact in the behavior editor. Load it, then choose which group and actor to duplicate. The original controller and the new one will run on the same inputs.",
    );
    let group = input(w, p, "Policy group", "Rule");
    let actor = input(w, p, "Policy role", "Position");
    let loaded = w.signal(None::<(u64, String)>);
    let row = look::wrap_row(w, p);
    s.button(w, row, "Load policy artifact", move |w| {
        let id = filled(w, s.e.model)?;
        w.set(s.e.reply, Arc::new(Value::Null));
        s.e.send(w, json!({"do":"model","task":{"export":id}}))?;
        let generation = w.peek(s.e.generation).ok_or("Editor closed")?;
        w.set(loaded, Some((generation, id)));
        Ok(())
    });
    s.button(w, row, "Compare with artifact", move |w| {
        use lince_laboratory::geist::scenarios::portable;
        let generation = w.peek(s.e.generation).ok_or("Editor closed")?;
        let id = filled(w, s.e.model)?;
        if w.peek(loaded).flatten() != Some((generation, id)) {
            return Err("Load the current artifact before comparing.".into());
        }
        let package = w.peek(s.e.reply).ok_or("Load a policy artifact.")?;
        let model = package
            .get("model")
            .filter(|v| v.is_object())
            .ok_or("Wait for a valid artifact response.")?;
        let mut trial = parse(w, study)?;
        let mut experiment = if let Some(d) = trial["program"].get("Drawing") {
            let drawing: portable::Drawing =
                serde_json::from_value(d.clone()).map_err(|e| e.to_string())?;
            json!(drawing.resolve()?)
        } else {
            trial["program"]["Experiment"].clone()
        };
        let name = filled(w, group)?;
        let target = filled(w, actor)?;
        let variants = experiment
            .get_mut("variants")
            .and_then(Value::as_array_mut)
            .ok_or("Choose an experiment with policy groups.")?;
        let mut candidate = variants
            .iter()
            .find(|v| v["name"].as_str() == Some(name.as_str()))
            .cloned()
            .ok_or("Unknown policy group.")?;
        let role = candidate
            .get_mut("roles")
            .and_then(Value::as_array_mut)
            .and_then(|rs| {
                rs.iter_mut()
                    .find(|v| v["name"].as_str() == Some(target.as_str()))
            })
            .ok_or("Unknown role.")?;
        let binding = role["driver"]["Policy"]["binding"].clone();
        role["driver"] = json!({"Policy":{"model":model,"binding":binding}});
        candidate["name"] = json!(format!("Artifact · {name}"));
        variants.push(candidate);
        trial["program"] = json!({"Experiment":experiment});
        trial["select"] = Value::Null;
        s.add(w, json!({"CompareSite":trial}))
    });
}

fn copy_editor(w: &mut World, f: NodeIdx, value: &Value) -> Result<(), String> {
    let text = value.to_string();
    if text.len() > 1 << 20 {
        return Err("This selection exceeds the text field limit. Use the individual operations or narrow the region.".into());
    }
    w.set_field_text(f, &text);
    Ok(())
}

fn advanced(w: &mut World, p: NodeIdx, s: Site) {
    note(
        w,
        p,
        "Edit last plan copies the original world and the exact steps behind the preview. Change any fields and try again. To continue from a saved branch, open it and supply a list of additional operations.",
    );
    let plan = input(w, p, "World and operations", "{}");
    let operations = input(w, p, "Additional operations", "[]");
    let row = look::wrap_row(w, p);
    s.button(w, row, "Edit last plan", move |w| {
        let mut request = s.current(w)?.request()?;
        if request["steps"].as_array().is_some_and(Vec::is_empty) {
            append(&mut request, json!("Audit"))?;
        }
        copy_editor(w, plan, &request)
    });
    s.button(w, row, "Try plan", move |w| {
        let request = parse(w, plan)?;
        if !request["world"].is_object() || !request["steps"].is_array() {
            return Err("Supply a world and a list of steps.".into());
        }
        s.trial(w, request)
    });
    s.button(w,row,"Continue",move|w|{
        let r=s.current(w)?;
        let head=r.reply.get("head").filter(|v|v.is_array()).ok_or("Open the saved branch first.")?;
        let operations=parse(w,operations)?;
        let mut request=r.request()?;
        for op in operations.as_array().filter(|ops|!ops.is_empty()).ok_or("Supply one or more additional operations.")? {
            append(&mut request,op.clone())?;
        }
        let call=json!({"do":"site","branch":r.sent.branch,"operation":{"do":"continue","head":head,"operations":operations}});
        s.submit(w,call,Some(request))
    });
    note(
        w,
        p,
        &format!(
            "Available operations include {}.",
            project::operations().join(", ")
        ),
    );
    let field = input(w, p, "Single operation", r#""Audit""#);
    let row = look::wrap_row(w, p);
    s.button(w, row, "Add operation", move |w| {
        let op = parse(w, field)?;
        s.add(w, op)
    });
    s.button(w, row, "Load last step", move |w| {
        let r = s.current(w)?;
        let mut request = r.request()?;
        copy_editor(w, field, last_operation(&mut request, &r)?)
    });
    s.button(w, row, "Replace last step", move |w| {
        let r = s.current(w)?;
        let mut request = r.request()?;
        *last_operation(&mut request, &r)? = parse(w, field)?;
        s.trial(w, request)
    });
    s.button(w, row, "Drop last step", move |w| {
        let r = s.current(w)?;
        let mut request = r.request()?;
        let step = r.receipt().ok_or("Try a plan first.")?["step"]
            .as_u64()
            .ok_or("Missing step")?;
        let steps = request["steps"].as_array_mut().ok_or("Missing step list")?;
        if !steps.iter().any(|s| s["id"].as_u64() == Some(step)) {
            return Err("Try an editable plan first.".into());
        }
        steps.retain(|s| s["id"].as_u64() != Some(step));
        if steps.is_empty() {
            append(&mut request, json!("Audit"))?;
        }
        s.trial(w, request)
    });
}
