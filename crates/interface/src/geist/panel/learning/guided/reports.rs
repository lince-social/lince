//! Keep large packages, request traces and optimizer moments out of the
//! display tree. The original result remains available for later actions.
use super::*;

fn number(v:&Value)->String {
    v.as_f64().filter(|x|x.is_finite()).map(|x|format!("{x:.5}")).unwrap_or_else(||"—".into())
}

fn vector(v:&Value)->String {
    let Some(v)=v.as_array() else{return "—".into()};
    let mut list=v.iter().take(8).map(number).collect::<Vec<_>>().join(", ");
    if v.len()>8 {list.push_str(" …");}
    list
}

fn title(w:&mut World,p:NodeIdx,t:&str) {
    look::paragraph(w,p,look::BODY,look::INK,t);
}

fn plans(w:&mut World,p:NodeIdx,r:&Value,predicted:bool) {
    let Some(scores)=r["scores"].as_array() else{return};
    let (label,field)=if predicted {("Predicted","best")} else {("Verified","selected")};
    let selected=r[field].as_u64().map(|v|format!("candidate {}",v.saturating_add(1)))
        .unwrap_or_else(||"no feasible choice".into());
    title(w,p,&format!("{label} · {selected}"));
    if predicted {
        note(w,p,&format!("{} model steps, {} repeated prefix steps reused. Verify in the simulation before relying on the ranking.",
            r["model_steps"],r["reused_prefix_steps"]));
    } else {
        let extent=if r["exhaustive"]==true {"Exhaustive"}else{"Partial"};
        note(w,p,&format!("{extent} replay · {} predicted safe but refused · {} feasible plans missed · extra cost {}",
            r["false_safe"],r["missed_feasible"],number(&r["regret"])));
        if let Some(action)=r["proposal"].get("action") {
            note(w,p,&format!("First proposed action [{}]. No action sent.",vector(action)));
        }
    }
    for entry in scores.iter().take(20) {
        let id=entry["index"].as_u64().unwrap_or_default().saturating_add(1);
        let verdict=entry["declined"].as_str().map(|s|s.chars().take(240).collect())
            .unwrap_or_else(||format!("cost {}",number(&entry["cost"])));
        note(w,p,&format!("Candidate {id} · {verdict}"));
    }
}

fn forecast(w:&mut World,p:NodeIdx,r:&Value) {
    let Some(horizons)=r["horizons"].as_array() else{return};
    title(w,p,"Prediction errors by channel");
    note(w,p,"Root mean square error in the original units. Compare with keeping the current reading and with linear prediction. The 95th percentile of absolute validation error is an estimate only.");
    for (i,h) in horizons.iter().enumerate() {
        if i>=4 && i+1!=horizons.len() && !(i+1).is_power_of_two() {continue;}
        title(w,p,&format!("{} steps · {} validation episodes · 95% [{}]",h["steps"],h["validation_episodes"],vector(&h["radius"])));
        for (name,key) in [("Validation","validation"),("Test","test"),("Stress","stress")] {
            let data=&h[key];
            if !data.is_object(){continue;}
            note(w,p,&format!("{name} · {} samples · model [{}] · unchanged [{}] · linear [{}]",
                data["samples"],vector(&data["rmse"]),vector(&data["persistence_rmse"]),vector(&data["linear_rmse"])));
            if data["event_recall"].is_number() || data["false_events"].as_u64().is_some_and(|v|v>0) {
                note(w,p,&format!("Event recall {} · {} missed · {} false · mean timing error {} ns",
                    number(&data["event_recall"]),data["misses"],data["false_events"],number(&data["mean_timing_error_ns"])));
            }
        }
    }
    plans(w,p,&r["ranking"],true);
}

fn settlement(w:&mut World,p:NodeIdx,r:&Value) {
    if !r["acceptance"].is_array(){return;}
    title(w,p,&format!("Pendulum · seed {} · chosen epoch {}",r["seed"],r["best_epoch"]));
    if r["complete"]!=true {
        note(w,p,"The frozen controller failed acceptance or package replay. Inspect the first differing trial.");
    }
    for (name,key) in [("Acceptance","acceptance"),("Stress","stress")] {
        let Some(list)=r[key].as_array() else{continue};
        let count=list.iter().filter(|trial|trial["trained"]["passed"]==true && trial["reloaded"]["passed"]==true).count();
        title(w,p,&format!("{name} · {count} of {} passed both training and reload paths",list.len()));
        for trial in list.iter().take(12) {
            let t=&trial["trained"];
            let ms=|name:&str|trial[name]["settlement_ms"].as_u64().map_or("—".into(),|t|t.to_string());
            note(w,p,&format!("Start [{}] in rad and rad/s · settle in ms · passive {} · damping {} · learned {} · reload {}",
                vector(&trial["scenario"]["start"]),ms("passive"),ms("damping"),ms("trained"),ms("reloaded")));
            note(w,p,&format!("Peak {} N·m · work {} J · {} violations · maximum path difference [{}]",
                number(&t["max_request_nm"]),number(&t["absolute_work_j"]),t["violations"],vector(&t["max_path_error"])));
            for key in ["trained","reloaded"] {
                if let Some(reason)=trial[key]["first_failure"]["reason"].as_str(){
                    note(w,p,&format!("{key} · {}",reason.chars().take(180).collect::<String>()));
                }
            }
        }
    }
}

fn independent(w:&mut World,p:NodeIdx,r:&Value) {
    if r["predicted"]!=true {return;}
    title(w,p,"Policy trained in a learned world");
    note(w,p,&format!("Predicted cost {} · ordinary {} · {} violations",
        number(&r["score"]),number(&r["ordinary"]),r["violations"]));
    let comparison=&r["independent"];
    let actual=&comparison["measured"];
    if !actual.is_object() {
        note(w,p,"This world has no independent simulator for replay. Its scores are advisory. An owner replay is required to offer the controller.");
        return;
    }
    note(w,p,&format!("Original simulator · cost {} · ordinary {} · {} violations · cost difference {}",
        number(&actual["score"]),number(&actual["ordinary"]),actual["violations"],number(&comparison["loss_difference"])));
    let first=comparison["first_saved_action_difference_ns"].as_u64().map(|ns|format!("{ns} ns"))
        .unwrap_or_else(||"none at the stored samples".into());
    note(w,p,&format!("Largest absolute error across saved state channels {} · first action difference {first}",
        number(&comparison["max_saved_state_error"])));
    if actual["violations"]!=0 {
        note(w,p,"The original simulator reported a failed requirement. Offering this controller is blocked.");
    }
}

fn evaluation(w:&mut World,p:NodeIdx,group:&str,t:&Value,unit:&str) {
    let Some(trials)=t["trials"].as_array() else{return};
    let failed=trials.iter().filter_map(|t|t["first_failure_ns"].as_u64()).min();
    let cap=trials.iter().filter_map(|t|t["worst_abs_command"].as_f64()).fold(0.,f64::max);
    let verdict=if t["feasible"]==true {"feasible".into()} else {
        failed.map_or("infeasible".into(),|ns|format!("first failure {} ms",ns as f64/1e6))
    };
    let name=t["node"].as_str().unwrap_or("unnamed");
    note(w,p,&format!("{group} · {name} · {verdict} · mean {} {unit} · largest action {cap:.5} · {} trials",
        number(&t["mean"]),trials.len()));
}

pub fn reports(w:&mut World,p:NodeIdx,e:Editor) {
    let body=look::column(w,p,4.);
    w.effect(move|w|{
        let r=w.get(e.reply);
        let result=&r["result"];
        if let Some(summary)=r.pointer("/capture/report/evidence/Learning/summary")
            .or_else(||result["OfflineRule"].get("summary")).and_then(Value::as_str)
        {title(w,body,&summary.chars().take(512).collect::<String>());}
        let estimate=&result["ExperimentCost"];
        if estimate.is_object(){
            title(w,body,"Experiment cost bound");
            note(w,body,&format!("{} steps · {} rows · {} scalar operations · {} bytes of policies",
                estimate["steps"],estimate["training_rows"],estimate["scalar_work"],estimate["policy_bytes"]));
        }
        let c=&result["Campaign"];
        if let Some(nodes)=c["validation"].as_object() {
            let unit=c["score_unit"].as_str().unwrap_or("");
            title(w,body,"Matched experiment results");
            for run in nodes.values().take(32) {evaluation(w,body,"Validation",run,unit);}
            if let Some(ids)=c["frontier"].as_array() {
                let names=ids.iter().filter_map(Value::as_str).take(32).collect::<Vec<_>>().join(", ");
                note(w,body,&format!("Alternatives trading score for cost · {names}"));
            }
            evaluation(w,body,"Held out",&c["withheld"],unit);
            note(w,body,if c["package"].is_object() {"A portable package is ready for transfer."}
                else if c["prediction_only"]==true {"Prediction alone cannot justify a live controller."}
                else {"No package passed the held-out requirements."});
        }
        let offer=&result["Transfer"];
        if let Some(backend)=offer["runtime"].as_str() {
            title(w,body,&format!("Transferred {backend} · sample every {} ticks · hold {} ticks",
                offer["sample_every"],offer["hold_steps"]));
            note(w,body,"The new package has passed private replay. Activation requires a new grant.");
        }
        forecast(w,body,&r);
        plans(w,body,&result["VerifiedPlan"],false);
        independent(w,body,&r);
        settlement(w,body,&r);
        for key in ["left","right"] {
            if r[key]["acceptance"].is_array() || r[key]["predicted"]==true {
                title(w,body,key);
                independent(w,body,&r[key]);
                settlement(w,body,&r[key]);
            }
        }
    });
}
