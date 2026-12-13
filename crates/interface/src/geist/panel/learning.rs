use super::*;

pub(super) fn controls(w: &mut World, p: NodeIdx, e: Editor) {
    accordion(w, p, "geist-training", "Train and compare", move |w, p| {
        training(w, p, e)
    });
    accordion(w, p, "geist-site", "Design alternatives", move |w, p| {
        super::site::site(w, p, e)
    });
}

fn training(w: &mut World, p: NodeIdx, e: Editor) {
    let channel = |name: &str| json!({"name":name,"unit":"1","kind":"Real","min":-1.0,"max":1.0});
    let snapshot = input(
        w,
        p,
        "Feature channels",
        &json!({"schema":{"identity":"selection","revision":1,
        "inputs":[channel("input")],"outputs":[channel("output")]},"values":[null]})
        .to_string(),
    );
    let period = input(w, p, "Period in nanoseconds", "16666667");
    e.command(w, p, "Find models for these channels", move |w| {
        let schema = parse(w, snapshot)?["schema"].clone();
        if !schema.is_object() {
            return Err("Choose a feature schema".into());
        }
        Ok(
            json!({"do":"read","call":{"owner":"laboratory","member":"library","version":1,
            "args":{"schema":schema,"period_ns":parse(w,period)?,"detail":true}}}),
        )
    });
    let data = input(w, p, "Training rows", "[]");
    let config = input(
        w,
        p,
        "Training configuration",
        &json!(lince_laboratory::geist::control::train::Config::default()).to_string(),
    );
    let episode = input(w, p, "Episode", "1");
    let inputs = input(
        w,
        p,
        "Recorded inputs",
        r#"[{"read":"/event/event/input"}]"#,
    );
    let targets = input(w, p, "Recorded results", r#"[{"read":"/event/result"}]"#);
    let demos = input(w, p, "Demonstrations", "[]");
    let note = input(w, p, "Private annotation", "");
    let correction = input(w, p, "Corrected target or null", "null");
    let mask = input(w, p, "Allowed classes or null", "null");
    let cohort = w.signal(0usize);
    lince_controls::select(
        w,
        p,
        "Episode assignment",
        ["Automatic", "Train", "Validation", "Test", "Stress"]
            .into_iter()
            .map(Arc::from)
            .collect(),
        cohort,
    );
    look::paragraph(
        w,
        p,
        look::SMALL,
        look::MUTED,
        "Open a binding and choose a committed ticket. Use a separate episode for each independent run. You can also enter corrected rows with episode, input and target.",
    );
    let row = look::wrap_row(w, p);
    for (label, batch) in [("Add recorded decision", false), ("Add history page", true)] {
        look::button(w, row, label, move |w| {
            let append = |w: &World| -> Result<Value, String> {
                let mut list = parse(w, demos)?;
                let selected = parse(w, e.binding)?;
                let mut entries = Vec::new();
                if batch {
                    let page = w.peek(e.reply).ok_or("Open History first")?;
                    for item in page.as_array().ok_or("Open History first")? {
                        if item["binding"] == selected
                            && matches!(item["status"].as_str(), Some("passed" | "committed"))
                            && let Some(ticket) = item["ticket"].as_str()
                        {
                            entries.push(ticket.to_owned());
                        }
                    }
                    if entries.is_empty() {
                        return Err(
                            "No accepted decisions for this revision on the current page".into(),
                        );
                    }
                } else {
                    entries.push(look::field_text(w, e.ticket).to_string());
                }
                let label = parse(w, correction)?;
                if batch && !label.is_null() {
                    return Err("Apply a correction to one ticket at a time".into());
                }
                let split = [
                    None,
                    Some("Train"),
                    Some("Validation"),
                    Some("Test"),
                    Some("Stress"),
                ][w.peek(cohort).unwrap_or_default()];
                let values = list.as_array_mut().ok_or("Use a list of demonstrations")?;
                let mut sample = json!({"binding":selected, "episode":parse(w,episode)?,
                    "inputs":parse(w,inputs)?,"targets":parse(w,targets)?,"correction":label,
                    "mask":parse(w,mask)?,"split":split,"note":look::field_text(w,note)});
                let mut index = values
                    .iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        (v["binding"] == selected).then_some((v["ticket"].as_str()?.to_owned(), i))
                    })
                    .collect::<std::collections::BTreeMap<_, _>>();
                for ticket in entries {
                    if let Some(&i) = index.get(&ticket) {
                        if !batch {
                            sample["ticket"] = json!(ticket);
                            values[i] = sample.clone();
                        }
                    } else {
                        sample["ticket"] = json!(ticket);
                        index.insert(ticket, values.len());
                        values.push(sample.clone());
                    }
                }
                Ok(list)
            };
            match append(w) {
                Ok(v) => put(w, demos, &v),
                Err(err) => e.say(w, err),
            }
        });
    }
    let row = look::wrap_row(w, p);
    for (caption, whole) in [("Remove decision", false), ("Remove episode", true)] {
        look::button(w, row, caption, move |w| {
            let edit = |w: &World| -> Result<Value, String> {
                let mut records = parse(w, demos)?;
                let source = parse(w, e.binding)?;
                let current = look::field_text(w, e.ticket);
                let id = parse(w, episode)?;
                records
                    .as_array_mut()
                    .ok_or("Use a demonstration list")?
                    .retain(|r| {
                        if whole {
                            r["episode"] != id
                        } else {
                            r["binding"] != source || r["ticket"] != current.as_str()
                        }
                    });
                Ok(records)
            };
            match edit(w) {
                Ok(v) => put(w, demos, &v),
                Err(err) => e.say(w, err),
            }
        });
    }
    look::paragraph(
        w,
        p,
        look::SMALL,
        look::MUTED,
        "History pages add accepted decisions from one revision in order. Add one ticket again to correct or annotate it. Declined actions need a correction. Assign all episodes explicitly or let the trainer split them. Removing a sample keeps the original receipt.",
    );
    let project_inputs = move |w: &World| -> Result<Value, String> {
        Ok(
            json!({"snapshot":parse(w,snapshot)?,"period_ns":parse(w,period)?,"rows":parse(w,data)?,
            "demonstrations":parse(w,demos)?,"config":parse(w,config)?}),
        )
    };
    e.command(w, p, "Prepare project", move |w| {
        Ok(json!({"do":"train","operation":{"Prepare":project_inputs(w)?}}))
    });
    let method = input(w, p, "Method", r#""Demonstrations""#);
    let provider = input(w, p, "External trainer name", "");
    let row = look::wrap_row(w, p);
    e.command(w, row, "Inspect trainer", move |w| {
        let name = look::field_text(w, provider);
        if name.trim().is_empty() {
            return Err("Enter an attached trainer name".into());
        }
        Ok(json!({"do":"train","operation":"DescribeProvider","provider":name}))
    });
    look::button(w, row, "Choose inspected trainer", move |w| {
        if let Some(description) = w.peek(e.reply)
            && description["id"].is_string()
            && description["revision"].is_string()
            && description["checkpoint_format"].is_string()
        {
            put(w, method, &json!({"Provider":description}));
        } else {
            e.say(w, "Inspect the selected trainer first");
        }
    });
    let row = look::wrap_row(w, p);
    for (caption, collected) in [
        ("Create job", false),
        ("Create from collected examples", true),
    ] {
        e.command(w,row,caption,move|w|{
            let (inputs,project)=w.peek(e.project).flatten().ok_or("Prepare a project first")?;
            if collected {
                if inputs.get("demonstrations").is_some() || !inputs["rows"].is_array() {
                    return Err("Choose Prepare collected training in Scenario experiments first".into());
                }
            } else if *inputs!=project_inputs(w)? {
                return Err("Prepare the changed form again or choose Create from collected examples".into());
            }
            let external=look::field_text(w,provider);
            Ok(json!({"do":"train","operation":{"Create":{"project":project,"method":parse(w,method)?,"lifetime":"Persistent"}},
                "provider":(!external.is_empty()).then_some(external)}))
        });
    }
    e.command(w, row, "List jobs", |_| {
        Ok(json!({"do":"train","operation":"List"}))
    });
    let row = look::wrap_row(w, p);
    for name in [
        "Estimate", "Enqueue", "Start", "Pause", "Resume", "Cancel", "Inspect", "Evaluate", "Fork",
        "Export",
    ] {
        e.command(w,row,name,move|w|{
            let external=look::field_text(w,provider);
            Ok(json!({"do":"train","operation":{(name):{"id":look::field_text(w,e.job)}},"provider":(!external.is_empty()).then_some(external)}))
        });
    }
    let other = input(w, p, "Other job ID", "");
    let cursor = input(w, p, "Events after sequence", "0");
    let row = look::wrap_row(w, p);
    e.command(w,row,"Compare jobs",move|w|Ok(json!({"do":"train","operation":{"Compare":{"id":look::field_text(w,e.job),"other":look::field_text(w,other)}}})));
    e.command(w,row,"Recent events",move|w|Ok(json!({"do":"train","operation":{"Inspect":{"id":look::field_text(w,e.job),"after":parse(w,cursor)?}}})));
    e.command(w, p, "Verify and use job artifact", move |w| {
        Ok(json!({"do":"model","task":{"job":look::field_text(w,e.job)}}))
    });
    let operation = input(
        w,
        p,
        "Training, comparison or forecast operation",
        r#""List""#,
    );
    e.command(w,p,"Run training operation",move|w|{
        let external=look::field_text(w,provider);
        Ok(json!({"do":"train","operation":parse(w,operation)?,"provider":(!external.is_empty()).then_some(external)}))
    });
}
