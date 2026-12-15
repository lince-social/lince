//! Read-only slices, controlled material corrections and guided planning.
//! The panel submits ordinary editable steps. Every final choice re-enters
//! the same validation and preview path as a manually authored operation.
use super::*;
mod hillside;
mod grant;
use lince_laboratory::geist::{control::model::Model, site::Study};

pub(super) fn pages(w: &mut World, p: NodeIdx, s: Site) {
    note(w, p, "Read part of the saved branch. A new head, task, selection or budget starts a fresh page. The allowance reserves room for your answer.");
    let task = input(w, p, "Purpose", "Review the selected area");
    let selection = input(w, p, "Projection", r#"{"Parts":{"parent":null,"bounds_m":null}}"#);
    let at = input(w, p, "Settled second or null", "null");
    let step = input(w, p, "Construction receipt or 0 for the adopted schedule", "0");
    let outlet = input(w,p,"Drainage outlet cell","0");
    let point = input(w,p,"Nearby point in metres","[0,0,0]");
    let component = input(w, p, "Component", "DryWood");
    let row = look::wrap_row(w, p);
    for (label, key) in [
        ("Parts", "Parts"), ("Observations", "Observations"), ("Stock", "Stock"),
        ("Terrain", "Terrain"), ("Construction", "Construction"),
        ("Nearby","Nearby"),("Catchment","Watershed"),("Component totals","Balances"),
        ("Lot family","Family"),("Reassess installed members","Installation"),
    ] {
        s.button(w, row, label, move |w| {
            let args = match key {
                "Parts" => json!({"parent":null,"bounds_m":null}),
                "Observations" => json!({"camera":filled(w,s.camera)?}),
                "Stock" => json!({"component":filled(w,component)?,"at_s":parse(w,at)?}),
                "Terrain" => json!({"from":[0,0],"until":[1,1]}),
                "Nearby" => json!({"point_m":parse(w,point)?,"radius_m":100.,"nearest":8}),
                "Watershed" => json!({"outlet":number(w,outlet)?}),
                "Family" => json!({"lot":number(w,s.lot)?}),
                "Balances" | "Installation" => {
                    put(w,selection,&json!(key));
                    return Ok(());
                }
                _ => json!({"step":number(w,step)?,"at_s":parse(w,at)?}),
            };
            put(w, selection, &json!({(key):args}));
            Ok(())
        });
    }
    let rows = input(w, p, "Maximum rows", "32");
    let bytes = input(w, p, "Maximum serialized bytes", "16384");
    let tokens = input(w, p, "Context tokens", "8192");
    let reply = input(w, p, "Reserved reply tokens", "1024");
    let row = look::wrap_row(w, p);
    for (label, next) in [("Start reading", false), ("Next slice", true)] {
        s.e.command(w, row, label, move |w| {
            let cursor = if next {
                w.peek(s.e.reply).and_then(|page| page.get("next").filter(|v| v.is_object()).cloned())
                    .ok_or("No continuation. Start a new selection.")?
            } else { Value::Null };
            Ok(json!({"do":"site","branch":filled(w,s.branch)?,"operation":{"do":"page",
                "query":{"task":filled(w,task)?,"projection":parse(w,selection)?,
                    "limit":number(w,rows)?,"bytes":number(w,bytes)?,"token_limit":number(w,tokens)?,
                    "reply_tokens":number(w,reply)?},"cursor":cursor}}))
        });
    }
    accordion(w,p,"geist-site-region","Grant a limited region to a behavior",move|w,p|{
        grant::controls(w,p,s,task,rows,bytes,tokens,reply)
    });
    exchange(w,p,s);
}

fn exchange(w: &mut World, p: NodeIdx, s: Site) {
    note(w,p,"Open the saved branch first. Native exchange carries the measured tracks, material ledger and receipts. A glTF file carries visible proxy boxes and terrain in metres. Both include the site frame.");
    let field = input(w,p,"Exported JSON or native site package","null");
    let ledger = input(w,p,"Fresh stock branch number","1001");
    let row = look::wrap_row(w,p);
    for (title,format) in [("Export native","native"),("Export glTF","gltf")] {
        s.e.command(w,row,title,move |w| {
            let r = s.current(w)?;
            let head = r.reply.get("head").filter(|v|v.is_array()).ok_or("Open the current branch first.")?;
            Ok(json!({"do":"site","branch":r.sent.branch,"operation":{"do":"export","format":format,"head":head}}))
        });
    }
    s.button(w,row,"Copy export to field",move |w| {
        let reply = w.peek(s.e.reply).ok_or("Export the current branch first.")?;
        let data = reply.get("data").filter(|v|v.is_object()).ok_or("No site export is available.")?;
        copy_editor(w,field,data)
    });
    s.button(w,row,"Preview native copy",move |w| {
        let package = parse(w,field)?;
        let ledger_branch = number(w,ledger)?;
        s.send(w,json!({"do":"draft","package":package,"ledger_branch":ledger_branch}))
    });
    note(w,p,"To preview a detached copy, enter a new branch name and stock branch number. Keep preserves the old branch and clears active behaviors and holds from the copy.");
}

pub(super) fn adjustment(w:&mut World,p:NodeIdx,s:Site,scale:NodeIdx,at:NodeIdx,dest:NodeIdx,tx:NodeIdx) {
    note(w, p, "Inspect the lot. Choose the original transaction, supply an independent weighing digest above and enter a new balanced transfer. Include any geometry correction in the same preview.");
    let prior = input(w, p, "Original transaction ID", "1");
    let reason = input(w, p, "Reason for the correction", "");
    let change = input(w, p, "Balancing transaction",
        r#"{"transaction":2,"holder":1,"geometry":1,"until_s":60,"inputs":[],"outputs":[],"boundary":"Internal"}"#);
    let geometry = input(w, p, "Matched geometry edit", r#"{"remove":{},"put":[]}"#);
    s.button(w,p,"Correct a loose lot's location",move |w| {
        let r=s.current(w)?;
        let trace=&r.receipt().ok_or("Inspect this lot first")?["outcome"]["Traced"];
        let lot=number(w,s.lot)?;
        let record=lookup(&trace["records"],lot)?;
        let source=number(w,prior)?;
        let fresh=number(w,tx)?;
        let now=number(w,at)?;
        if source==fresh || trace["lot"].as_u64()!=Some(lot) || !record["current"].is_object()
            || !record["installed"].is_null() || record["available_g"]!=record["current"]["grams"]
            || !trace["events"].as_array().into_iter().flatten().any(|event|
                event["transaction"].as_u64()==Some(source) && event["receipt"].is_array()
                    && event["products"].get(lot.to_string()).is_some())
        {
            return Err("Choose an available loose lot, its original posted transaction and a new transfer ID".into());
        }
        let next=forms::relocate(r.world()?,lot,number(w,dest)?,fresh,
            now.checked_add(1).ok_or("The stock clock is exhausted")?)?;
        put(w,change,&next);
        put(w,geometry,&json!({"remove":{},"put":[]}));
        s.e.say(w,"Review the destination. Enter the reason and independent evidence before previewing.");
        Ok(())
    });
    s.button(w, p, "Preview correction", move |w| {
        let r = s.current(w)?;
        let source = number(w, prior)?;
        let trace = &r.receipt().ok_or("Inspect the lot first.")?["outcome"]["Traced"];
        if trace["lot"].as_u64() != Some(number(w, s.lot)?) {
            return Err("Inspect the selected lot before editing its history.".into());
        }
        let digest = trace["events"].as_array().into_iter().flatten()
            .find(|v| v["transaction"].as_u64() == Some(source))
            .and_then(|event| event.get("receipt")).filter(|v| v.is_array())
            .ok_or("Choose a posted transaction for the selected material family.")?;
        let op = json!({"CorrectStock":{
            "prior_receipt":digest,"prior_transaction":source,"reason":filled(w,reason)?,
            "expected_ledger":trace["ledger_revision"],"at_s":number(w,at)?,
            "change":parse(w,change)?,"edit":parse(w,geometry)?,"evidence":evidence(w,scale)?
        }});
        s.add(w, op)
    });
}

pub(super) fn study(w: &mut World, p: NodeIdx, s: Site) {
    note(w, p, "Start a fresh branch for a surveyed or synthetic site. Edit the trees, brief and terrain together. Choose Direct, Sequential or Supernatural transport in the study. The support and soil estimates describe a simulation.");
    let data = input(w, p, "Current timber study", "null");
    let prior = input(w, p, "Earlier study for dependency comparison", "null");
    let row = look::wrap_row(w, p);
    s.button(w, row, "Load synthetic hillside", move |w| {
        copy_editor(w, data, &json!(Study::default()))
    });
    s.button(w, row, "Remember before editing", move |w| {
        let original = parse(w, data)?;
        if !original.is_object() {
            return Err("Load a study first.".into());
        }
        copy_editor(w, prior, &original)
    });
    hillside::controls(w,p,s,data);
    note(w,p,"For an existing registered site, use a calibrated Views observation and one-metre terrain. Supply a matching brief with its own clock and registration. Grade the measured trees independently before planning.");
    let row = look::wrap_row(w,p);
    s.button(w,row,"Read registered survey",move |w| {
        let study = parse(w,data)?;
        s.add(w,json!({"FromSurvey":study}))
    });
    s.button(w,row,"Load measured trees",move |w| {
        let r = s.current(w)?;
        let updated = r.receipt().and_then(|v|v["outcome"].get("Study")).ok_or("Read the registered survey first.")?;
        copy_editor(w,data,updated)
    });
    s.button(w,row,"Plan on this site",move |w| {
        let study = parse(w,data)?;
        s.add(w,json!({"Build":{"study":study,"select":null}}))
    });
    let row = look::wrap_row(w,p);
    for (title, revisit) in [("Survey and plan", false), ("Replan changed site", true)] {
        s.button(w, row, title, move |w| {
            let study: Study = serde_json::from_value(parse(w,data)?).map_err(|e| e.to_string())?;
            let owner = filled(w, s.branch)?;
            let request = if revisit {
                let old = serde_json::from_value(parse(w,prior)?).map_err(|e| e.to_string())?;
                let world = project::World::surveyed(owner, &study)?;
                project::Request::new(world, vec![project::Operation::Replan {
                    prior: Box::new(old), study: Box::new(study), select: None,
                }])
            } else {
                project::Request::homestead(owner, study)?
            };
            s.trial(w, json!(request))
        });
    }
    note(w, p, "Rank feasible alternatives with a six-input numerical model or rule. Smaller scores come first. The preview still requires your choice.");
    for columns in [project::Columns::ConstructionV1, project::Columns::LayoutV1] {
        note(w, p, &format!("{columns:?} · x0–x5 · {}", columns.names().join(", ")));
    }
    let rule = input(w, p, "Planning score", "x3 - x4");
    let model = input(w, p, "Optional verified model payload", "null");
    s.button(w, p, "Rank reviewed choices", move |w| {
        let r = s.current(w)?;
        let receipt = r.receipt().ok_or("Preview a layout first.")?;
        let outcome = &receipt["outcome"];
        let columns = if outcome["Construction"].is_object() {
            project::Columns::ConstructionV1
        } else if outcome["Plan"].is_object() {
            project::Columns::LayoutV1
        } else {
            return Err("Preview the planning step before ranking it.".into());
        };
        let mut machine = parse(w,model)?;
        if machine.is_null() {
            machine = json!(Model::rule(&filled(w,rule)?,6,1)?);
        }
        s.add(w, json!({"Rank":{"step":receipt["step"],"columns":columns,"model":machine}}))
    });
}

pub(super) fn summary(w: &mut World, p: NodeIdx, s: Site, r: &Review, outcome: &Value) {
    if r.reply["frame_replay"] == true {
        note(w, p, "The raw frames stay with this editor. Keep replays them and publishes the derived evidence.");
    }
    for item in outcome["Observed"]["profiles"].as_array().into_iter().flatten().take(6) {
        note(w, p, &format!("Primitive {} · {} · {} visible points · {} measured sections · {}",
            item["first_primitive"], item["label"].as_str().unwrap_or("unknown"),
            item["visible"], item["slices"].as_array().map_or(0, Vec::len),
            item["next_measurement"].as_str().unwrap_or_default()));
    }
    if let Some(a) = outcome["Corrected"].get("adjustment") {
        note(w, p, &format!("Correction {} links to {} · {}", a["transaction"],
            a["prior_transaction"], a["reason"].as_str().unwrap_or_default()));
    }
    for e in outcome["Traced"]["events"].as_array().into_iter().flatten().rev().take(6) {
        note(w, p, &format!("Transaction {} · {} · {}", e["transaction"],
            e.get("posted_s").and_then(Value::as_u64).map_or_else(|| "held".into(), |t| format!("posted at {t} s")),
            e["correction"]["reason"].as_str().unwrap_or("original")));
    }
    if let Some(rank) = outcome.get("Ranked") {
        note(w, p, "The original search order remains visible in the choice numbers.");
        let row = look::wrap_row(w, p);
        for entry in rank["scores"].as_array().into_iter().flatten().take(16) {
            let choice = entry["choice"].clone();
            let title = format!("Try {} · score {:.3}{}", entry["index"].as_u64().unwrap_or_default() + 1,
                entry["score"].as_f64().unwrap_or_default(), if choice == rank["baseline"] { " · first found" } else { "" });
            s.button(w, row, &title, move |w| s.select(w, &choice));
        }
    }
    let Some(study) = outcome.get("Construction") else { return };
    if let Some(rev) = study.get("revision") {
        let reuse = &rev["reuse"];
        note(w, p, &format!("Changed trees {} · {} dependent schedules · {} terrain and {} support hits · {} bytes reused",
            rev["changed_trees"], rev["effects"].as_array().map_or(0, Vec::len),
            reuse["terrain_hits"], reuse["support_hits"], reuse["reused_bytes"]));
    }
    for item in study["unresolved"].as_array().into_iter().flatten().take(4) {
        note(w, p, item.as_str().unwrap_or_default());
    }
    for item in study["rejected"].as_array().into_iter().flatten().take(4) {
        note(w, p, item["reason"].as_str().unwrap_or_default());
    }
    if let Some(plan) = study.get("selected").filter(|v| v.is_object()) {
        timeline(w,p,s,r,plan);
    } else {
        for option in study["alternatives"].as_array().into_iter().flatten().take(16) {
            note(w, p, &format!("{} · cost {} · {} s · {:.2} h sunlight · {:.2} m³ cut · {:.1} kg·m haul",
                option["name"].as_str().unwrap_or_default(), option["cost_minor"], option["duration_s"],
                option["garden_hours"].as_f64().unwrap_or_default(), option["cut_m3"].as_f64().unwrap_or_default(),
                option["haul_kg_m"].as_f64().unwrap_or_default()));
        }
    }
}

fn timeline(w: &mut World, p: NodeIdx, s: Site, r: &Review, plan: &Value) {
    let Some(steps) = plan["steps"].as_array() else { return };
    let end = steps.len();
    let index = w.get(s.progress).min(end);
    let step = index.checked_sub(1).and_then(|i| steps.get(i));
    let at = step.and_then(|v| v["until_s"].as_u64()).unwrap_or_default();
    note(w, p, &format!("{} · {index} of {end} complete · {at} s · {}",
        plan["mode"].as_str().unwrap_or_default(),
        step.and_then(|v| v["label"].as_str()).unwrap_or("Original survey")));
    let row = look::wrap_row(w, p);
    for (label, to) in [("Before",0), ("Back",index.saturating_sub(1)),
        ("Forward",(index+1).min(end)), ("Finished",end)] {
        look::button(w, row, label, move |w| w.set(s.progress, to));
    }
    if let Some(v) = step {
        note(w,p,&format!("{} · {} trips · transaction {} · prerequisites {}",
            v["tool"].as_str().unwrap_or_default(),v["trips"],v["transaction"],v["after"]));
    }
    let Some(receipt) = r.receipt() else { return };
    let original = r.sent.input.as_ref().and_then(|request|
        request["steps"].as_array()?.iter().find(|entry| entry["id"] == receipt["step"]))
        .and_then(|entry| entry["operation"].get("Build").or_else(|| entry["operation"].get("Replan")))
        .map(|v| &v["study"]);
    if let Some(source) = original {
        plot(w, p, s, source, plan, step, at);
    }
    let ledger = &plan["ledger"];
    let postings = ledger["book"]["postings"].as_array().map(Vec::as_slice).unwrap_or_default();
    let row = look::wrap_row(w, p);
    for m in plan["members"].as_array().into_iter().flatten() {
        let Some(id) = m["lot"].as_u64() else { continue };
        let Some(tree) = m["tree"].as_u64() else { continue };
        let subject = receipt["outcome"]["Construction"]["source_tracks"]
            .get(tree.to_string()).and_then(Value::as_u64).unwrap_or(tree);
        let issued = postings.iter().rev().find(|post|
            post["at_s"].as_u64().is_some_and(|t| t <= at)
                && post["change"]["outputs"].as_array().is_some_and(|items|
                    items.iter().any(|item| item["lot"]["id"].as_u64() == Some(id))));
        let place = issued.and_then(|post| post["change"]["outputs"].as_array())
            .and_then(|items| items.iter().find(|item| item["lot"]["id"].as_u64() == Some(id)))
            .and_then(|item| item["lot"]["at"].as_u64())
            .and_then(|id| lookup(&ledger["locations"],id).ok())
            .and_then(|v| v["name"].as_str()).unwrap_or("awaiting cut");
        let title = format!("{} · T{tree:02} · {place}", m["name"].as_str().unwrap_or_default());
        let caption = format!("T{tree:02} · length {} mm · offcut {} mm · trim {} g · saw residue {} g. Inspect lot {id} for the full material history.",
            m["length_mm"],m["offcut_mm"],m["trim_g"],m["kerf_g"]);
        let part = r.world().ok().and_then(|v| v["parts"].as_object())
            .and_then(|parts| parts.iter().find(|(_,part)| part["stock"]["lot"].as_u64()==Some(id)))
            .map(|(id,_)| id.clone());
        let camera = original.and_then(|v| v["capture"]["camera"].as_str()).map(str::to_owned);
        look::button(w, row, &title, move |w| {
            w.set_field_text(s.lot, &id.to_string());
            w.set_field_text(s.subject, &subject.to_string());
            if let Some(part) = &part { w.set_field_text(s.part, part); }
            if let Some(camera) = &camera { w.set_field_text(s.camera, camera); }
            s.e.say(w, caption.clone());
        });
    }
    if index == end {
        note(w, p, &format!("Modeled ridge deflection {:.2} mm · settlement {:.2} mm · minimum garden sun {:.2} h",
            plan["support"]["ridge_deflection_mm"].as_f64().unwrap_or_default(),
            plan["support"]["settlement_mm"].as_f64().unwrap_or_default(),
            plan["garden_hours"].as_f64().unwrap_or_default()));
        for assumption in plan["assumptions"].as_array().into_iter().flatten() {
            note(w, p, assumption.as_str().unwrap_or_default());
        }
    }
}

fn cell(v: &Value) -> Option<[usize;2]> {
    Some([v[0].as_u64()? as usize, v[1].as_u64()? as usize])
}

// Keep the number of drawing nodes bounded independently of the survey.
// An aggregate cell is labelled with the highest-priority feature it contains.
fn plot(w: &mut World, p: NodeIdx, s: Site, origin: &Value, plan: &Value, step: Option<&Value>, at: u64) {
    let Some([width, height]) = cell(&origin["size"]) else { return };
    if !(1..=256).contains(&width) || !(1..=256).contains(&height) { return; }
    let scale = width.div_ceil(20).max(height.div_ceil(16));
    let (nx, ny) = (width.div_ceil(scale), height.div_ceil(scale));
    let mut tiles = vec![(0u8, "·", [0usize;2]); nx * ny];
    for y in 0..ny {
        for x in 0..nx {
            tiles[y * nx + x].2 = [x * scale, y * scale];
        }
    }
    let mut mark = |[x,y]: [usize;2], priority, label: &'static str| {
        if x < width && y < height {
            let block = &mut tiles[y / scale * nx + x / scale];
            if priority > block.0 {
                *block = (priority, label, [x,y]);
            }
        }
    };
    let entries = |value: &Value| value.as_array().into_iter().flatten().filter_map(cell).collect::<Vec<_>>();
    for c in entries(&origin["obstacles"]) { mark(c,3,"×"); }
    for c in entries(&origin["drainage"]) { mark(c,4,"≈"); }
    let mut removed = BTreeSet::new();
    let (mut graded,mut beds,mut built) = (false,false,false);
    for post in plan["ledger"]["book"]["postings"].as_array().into_iter().flatten() {
        if post["at_s"].as_u64().is_none_or(|t| t > at) { continue; }
        for portion in post["change"]["inputs"].as_array().into_iter().flatten() {
            if let Some(id) = portion["lot"].as_u64() { removed.insert(id); }
            graded |= portion["component"] == "Mineral";
            beds |= portion["component"] == "Topsoil";
        }
        built |= post["change"]["boundary"].get("Import").is_some();
    }
    for t in origin["trees"].as_array().into_iter().flatten().filter(|v| v["present"] == true) {
        let c = [0,1].map(|i| t["base_m"][i].as_f64().unwrap_or_default() as usize);
        if t["id"].as_u64().is_some_and(|id| removed.contains(&id)) {
            mark(c,1,"○");
        } else if t["protected"] == true {
            mark(c,6,"P");
        } else {
            mark(c,2,"T");
        }
    }
    if let Some([x,y]) = cell(&plan["layout"]["site"]) {
        let (dx,dy) = if plan["layout"]["rotated"] == true { (3,4) } else { (4,3) };
        if graded || built {
            for a in x..x+dx {
                for b in y..y+dy {
                    mark([a,b],5,if built { "H" } else { "□" });
                }
            }
        }
        if beds || built {
            for a in x+5..x+7 {
                for b in y..y+3 { mark([a,b],5,"G"); }
            }
        }
    }
    if graded && let Some(c) = cell(&origin["pile"]) { mark(c,5,"S"); }
    if let Some(step) = step {
        for c in entries(&step["route"]) { mark(c,7,"•"); }
    }
    note(w,p,&format!("North ↑ · one square spans {scale} m. T tree · P protected · ○ removed · × barrier · ≈ water · • route · □ pad · H building area · G garden · S stockpile"));
    let grid = look::column(w,p,1.);
    for y in (0..ny).rev() {
        let row = look::row(w,grid,1.);
        for x in 0..nx {
            let (priority, glyph, [a,b]) = tiles[y * nx + x];
            let z = origin["elevations_m"][a + b * width].as_f64().unwrap_or_default();
            let target = plan["terrain_m"][a + b * width].as_f64().unwrap_or(z);
            let title = format!("East {a} m · north {b} m · original {z:.3} m · planned {target:.3} m · {:.3} m change. Plan totals include {} g excavation, {} g fill and {} g stockpiled.",
                target - z, plan["earth"]["bank_g"], plan["earth"]["fill_g"], plan["earth"]["pile_g"]);
            let item = w.label(row, LayoutStyle::default().w(Sizing::Fixed(11.)).h(Sizing::Fixed(14.)),
                look::text(11., if priority == 0 { look::MUTED } else { look::ACCENT }), glyph);
            look::make_button(w,item,Some(Arc::from(title.as_str())),move|w|s.e.say(w,title.clone()));
        }
    }
}
