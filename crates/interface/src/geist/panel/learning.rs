use super::*;

pub(super) fn controls(w: &mut World, p: NodeIdx, e: Editor) {
    accordion(w, p, "geist-training", "Train and compare", move |w, p| {
        training(w, p, e)
    });
    accordion(w, p, "geist-site", "Design alternatives", move |w, p| {
        site(w, p, e)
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
    look::paragraph(
        w,
        p,
        look::SMALL,
        look::MUTED,
        "Open a binding and choose a committed ticket. Use a separate episode for each independent run. You can also enter corrected rows with episode, input and target.",
    );
    look::button(w, p, "Add recorded decision", move |w| {
        let append = |w: &World| -> Result<Value, String> {
            let mut list = parse(w, demos)?;
            list.as_array_mut().ok_or("Use a list of demonstrations")?.push(json!({
                "binding":parse(w,e.binding)?,"ticket":look::field_text(w,e.ticket),"episode":parse(w,episode)?,
                "inputs":parse(w,inputs)?,"targets":parse(w,targets)?
            }));
            Ok(list)
        };
        match append(w) {
            Ok(v) => put(w, demos, &v),
            Err(reason) => e.say(w, reason),
        }
    });
    e.command(w, p, "Prepare project", move |w| {
        Ok(json!({"do":"train","operation":{"Prepare":{
            "snapshot":parse(w,snapshot)?,"period_ns":parse(w,period)?,"rows":parse(w,data)?,
            "demonstrations":parse(w,demos)?,"config":parse(w,config)?
        }}}))
    });
    let method = input(w, p, "Method", r#""Demonstrations""#);
    let provider = input(w, p, "External trainer name", "");
    let row = look::wrap_row(w, p);
    e.command(w,row,"Create job",move|w|{
        let project=w.peek(e.project).ok_or("Project closed")?;
        if project.is_null(){return Err("Prepare a project first".into());}
        let external=look::field_text(w,provider);
        Ok(json!({"do":"train","operation":{"Create":{"project":project,"method":parse(w,method)?,"lifetime":"Persistent"}},
            "provider":(!external.is_empty()).then_some(external)}))
    });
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

fn site(w: &mut World, p: NodeIdx, e: Editor) {
    let branch = input(w, p, "Private branch", "alternative");
    let plan = input(w, p, "World and operations", "{}");
    let operations = input(w, p, "Additional operations", "[]");
    let row = look::wrap_row(w, p);
    for (name, mode) in [
        ("Open branch", "inspect"),
        ("Sample plan", "example"),
        ("Try plan", "preview"),
        ("Continue", "continue"),
        ("Keep", "keep"),
        ("Undo", "undo"),
    ] {
        e.command(w, row, name, move |w| {
            let response = w.peek(e.reply).ok_or("No active trial")?;
            let mut op = json!({"do":mode});
            match mode {
                "preview" => op["input"] = parse(w, plan)?,
                "continue" => {
                    op["head"] = response["head"].clone();
                    op["operations"] = parse(w, operations)?;
                }
                "keep" => {
                    op["candidate"] = response["candidate"].clone();
                    op["ticket"] = json!(Pid::generate().ulid());
                }
                "undo" => {
                    op["head"] = response["head"].clone();
                    op["ticket"] = json!(Pid::generate().ulid());
                }
                _ => {}
            }
            Ok(json!({"do":"site","branch":look::field_text(w,branch),"operation":op}))
        });
    }
    look::button(w, p, "Edit last plan", move |w| {
        if let Some(value) = w.peek(e.reply) {
            put(w, plan, &value);
        }
    });
}
