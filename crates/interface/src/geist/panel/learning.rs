use super::*;
mod studies;
mod controller;
mod guided;
mod reuse;

pub(super) fn controls(w: &mut World, p: NodeIdx, e: Editor, selection:bool) {
    let title=if selection {"Teach"}else{"Train and compare"};
    accordion(w, p, "geist-training", title, move |w, p| {
        training(w, p, e)
    });
    accordion(w, p, "geist-site", "Design alternatives", move |w, p| {
        super::site::site(w, p, e)
    });
}

fn training(w: &mut World, p: NodeIdx, e: Editor) {
    guided::reports(w,p,e);
    accordion(w,p,"geist-walkthroughs","Try a learning study",move|w,p|guided::studies(w,p,e));
    accordion(w, p, "geist-settle", "Settle a pendulum", move |w, p| {
        look::paragraph(w, p, look::SMALL, look::MUTED,
            "Teach a one-metre pendulum to brake with up to 0.5 N·m. Create one job per seed. Start each job below, then Evaluate to compare the frozen controller against passive motion and damping. The report includes text input and package replay.");
        let epochs = input(w, p, "Epochs (1–20)", "20");
        let row = look::wrap_row(w, p);
        for seed in lince_laboratory::geist::control::train::settle::SEEDS {
            e.command(w, row, &format!("Create seed {seed}"), move |w| {
                Ok(json!({"do":"train","operation":{"CreateSettling":{
                    "seed":seed,"epochs":parse(w,epochs)?,"lifetime":"Persistent"
                }}}))
            });
        }
    });
    let channel = |name: &str| json!({"name":name,"unit":"1","kind":"Real","min":-1.0,"max":1.0});
    let snapshot = input(
        w,
        p,
        "Feature channels",
        &json!({"schema":{"identity":"selection","revision":1,
        "inputs":[channel("input")],"outputs":[channel("output")]},"values":[null]})
        .to_string(),
    );
    accordion(w,p,"geist-channel-form","Choose readings and actions",move|w,p|guided::channels(w,p,e,snapshot));
    accordion(w,p,"geist-forecast","Predict a selection",move|w,p|forecast(w,p,e,snapshot));
    studies::controls(w, p, e, snapshot);
    accordion(w,p,"geist-controller","Prepare a controller from connections",move|w,p|{
        controller::controls(w,p,e,snapshot)
    });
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
    accordion(w,p,"geist-policy-import","Import or teach from a model",move|w,p|{
        guided::teachers(w,p,e,data,config)
    });
    accordion(w,p,"geist-example-entry","Add examples by hand",move |w,p| {
        guided::examples(w,p,e,snapshot,data,config,episode)
    });
    let inputs = input(
        w,
        p,
        "Recorded inputs",
        r#"[{"read":"/event/event/input"}]"#,
    );
    let encoder = w.signal(0usize);
    lince_controls::select(w,p,"Encode recorded observations",
        ["Input expressions", "Current conversion graph"].into_iter().map(Arc::from).collect(),encoder);
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "A conversion graph reads only the original event, readings and prior memory. Export one value per input channel using its name and unit. Decisions, labels and effects are kept separate. No provider runs during preparation.");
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
    let initial=input(w,p,"Initial dense model for fine-tuning, optional","");
    let row=look::wrap_row(w,p);
    look::button(w,row,"Start from selected artifact",move|w|{
        let name=look::field_text(w,e.model);
        w.set_field_text(initial,&name);
    });
    look::button(w,row,"Start from scratch",move|w|w.set_field_text(initial,""));
    let project_inputs = move |w: &World| -> Result<Value, String> {
        let mut samples = parse(w,demos)?;
        let codec = if w.peek(encoder)==Some(1) {
            for sample in samples.as_array_mut().ok_or("Choose recorded decisions")? {
                sample.as_object_mut().ok_or("Invalid recording")?.remove("inputs");
            }
            parse(w,e.draft)?
        } else { Value::Null };
        let initial=look::field_text(w,initial);
        Ok(
            json!({"snapshot":parse(w,snapshot)?,"period_ns":parse(w,period)?,"rows":parse(w,data)?,
            "demonstrations":samples,"config":parse(w,config)?,"encoder":codec,
            "initial_artifact":(!initial.trim().is_empty()).then_some(initial.trim())}),
        )
    };
    e.command(w, p, "Prepare project", move |w| {
        Ok(json!({"do":"train","operation":{"Prepare":project_inputs(w)?}}))
    });
    let method = input(w, p, "Method", r#""Demonstrations""#);
    let frames=input(w,p,"Sequence length","4");
    let row=look::wrap_row(w,p);
    for (title,method_name) in [("Imitate","Demonstrations"),("Fine-tune","FineTune"),("Fit a rule","Rule")] {
        look::button(w,row,title,move|w|put(w,method,&json!(method_name)));
    }
    look::button(w,row,"Use a sequence",move|w|match parse(w,frames) {
        Ok(count)=>put(w,method,&json!({"Sequence":{"frames":count}})),
        Err(why)=>e.say(w,why),
    });
    let row=look::wrap_row(w,p);
    for (label,loss) in [("Regression","Mse"),("Classification","CrossEntropy")] {
        look::button(w,row,label,move|w|match parse(w,config) {
            Ok(mut cfg) if cfg.is_object()=>{cfg["loss"]=json!(loss);put(w,config,&cfg)},
            _=>e.say(w,"Check the training configuration"),
        });
    }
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
        "Estimate", "Enqueue", "Start", "Pause", "Resume", "Cancel", "Inspect", "Wait", "Evaluate", "Fork",
        "Offer", "Export",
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
    accordion(w,p,"geist-reuse-training","Use a trained policy or predictor",move|w,p|{
        reuse::controls(w,p,e,snapshot)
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

fn forecast_defaults() -> Result<(Value, Value, Value), String> {
    use lince_laboratory::geist::control::{
        forecast::{Capture, Reference}, model::Model, project::Project, trial,
    };
    let mut project = Project::new(trial::World::default())?;
    project.problem.goal.horizon = 8;
    let snapshot = project.snapshot()?;
    let mut candidates = vec![];
    for (label, torque) in [("Passive", 0.), ("Brake", -0.25), ("Push", 0.25)] {
        let steps: Vec<_> = (0..8).map(|i| json!({
            "duration_ns":project.binding().period_ns, "events":[],
            "action":[if i == 0 { torque } else { 0. }],
        })).collect();
        candidates.push(json!({"label":label,"steps":steps}));
    }
    let plan = json!({
        "generation":snapshot.schema.digest()?, "start_id":Reference::start_id(&project.problem)?,
        "start":snapshot.values,"memory":[], "effort":0.01, "minimum_validation_episodes":1,
        "goals":[{"port":0,"target":0.0,"min":-1.0,"max":1.0,"weight":1.0,
            "terminal_weight":1.0,"max_error":0.05}], "candidates":candidates,
    });
    let mut problem = project.problem.clone();
    problem.goal.horizon = 80;
    let capture = Capture {
        problem, episodes: 24, seed: 7,
        teacher: Some(Model::rule("m0 = m0 + 0.23; 0.5 * sin(m0)", 2, 1)?),
    };
    Ok((json!(capture), plan, json!(project)))
}

fn forecast(w: &mut World, p: NodeIdx, e: Editor, snapshot: NodeIdx) {
    let (capture, plan, project) = match forecast_defaults() {
        Ok(defaults) => defaults,
        Err(message) => { e.say(w, message); return; }
    };
    look::paragraph(w, p, look::SMALL, look::MUTED,
        "Measure a private simulation, or supply recorded transitions for a selection. Enter null for the teacher to observe ordinary behavior. Use Start below after creating the job. A forecast can rank plans but cannot issue commands.");
    let native = input(w, p, "Private capture", &capture.to_string());
    let recorded = input(w, p, "Recorded dataset or ordered journal", "{}");
    let config = input(w, p, "Forecast training settings", &json!(
        lince_laboratory::geist::control::train::Config::default()
    ).to_string());
    let method = input(w, p, "Predictor method", r#""Demonstrations""#);
    let example_encoder=lince_laboratory::geist::control::model::Model::rule(
        "sin(x0),cos(x0),x1,x2,x3",4,5).ok();
    let encoder = input(w, p, "Frozen state encoder for latent fitting", &json!(example_encoder).to_string());
    accordion(w,p,"geist-manual-forecast","Enter an observation log",move |w,p| {
        guided::journal(w,p,e,snapshot,recorded)
    });
    let row = look::wrap_row(w, p);
    look::button(w, row, "Use direct prediction", move |w| put(w, method, &json!("Demonstrations")));
    look::button(w, row, "Use latent prediction", move |w| match parse(w, encoder) {
        Ok(model) => put(w, method, &json!({"Latent":{"encoder":model}})),
        Err(reason) => e.say(w, reason),
    });
    let row = look::wrap_row(w, p);
    for (caption, operation, field, source) in [
        ("Capture and create job", "CaptureForecast", "capture", native),
        ("Use dataset", "CreateForecast", "data", recorded),
        ("Use journal", "CreateForecastLog", "journal", recorded),
    ] {
        e.command(w, row, caption, move |w| Ok(json!({"do":"train","operation":{(operation):{
            (field):parse(w,source)?, "config":parse(w,config)?,
            "method":parse(w,method)?, "lifetime":"Persistent"
        }}})));
    }
    let horizon = input(w, p, "Forecast steps", "8");
    let event = input(w, p, "Event threshold or null", r#"{"port":0,"threshold":0}"#);
    let plan = input(w, p, "Candidate plans", &plan.to_string());
    let row = look::wrap_row(w, p);
    for (caption, rank) in [("Show held-out errors", false), ("Rank plans", true)] {
        e.command(w, row, caption, move |w| Ok(json!({"do":"train","operation":{"Forecast":{
            "id":look::field_text(w,e.job), "horizon":parse(w,horizon)?, "event":parse(w,event)?,
            "plan": if rank { parse(w,plan)? } else { Value::Null },
        }}})));
    }
    let reference = input(w, p, "Original controller project", &project.to_string());
    let trials = input(w, p, "Owner trial limit", "3");
    accordion(w,p,"geist-guided-forecast","Configure private trials",move |w,p| {
        guided::ForecastForm { native, plan, reference, trials, config, horizon, event, encoder, method }
            .show(w,p,e)
    });
    let row = look::wrap_row(w, p);
    for (caption, use_ranking) in [("Verify ranked plans", true), ("Search without a model", false)] {
        e.command(w, row, caption, move |w| {
            let ranking = if use_ranking {
                let reply = w.peek(e.reply).ok_or("Rank the plans first")?;
                if !reply["ranking"].is_object() {
                    return Err("Rank the plans first".into());
                }
                reply["ranking"].clone()
            } else { Value::Null };
            Ok(json!({"do":"model","task":{"VerifyPlan":{
                "problem":parse(w,reference)?["problem"],"plan":parse(w,plan)?,
                "ranking":ranking,"trials":parse(w,trials)?,
            }}}))
        });
    }
    let forcing = input(w, p, "Fixed external inputs for simulated training", "[]");
    let policy = input(w, p, "Policy optimizer for simulated training", r#""Reward""#);
    e.command(w, p, "Create policy job in this forecast", move |w| {
        Ok(json!({"do":"train","operation":{"TrainInForecast":{
            "id":look::field_text(w,e.job),"events":parse(w,forcing)?,"method":parse(w,policy)?,
            "project":parse(w,reference)?,"lifetime":"Persistent"
        }}}))
    });
}
