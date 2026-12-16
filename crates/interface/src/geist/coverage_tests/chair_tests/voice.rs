//! The source is the real Square worker with generated stereo pulses.
//! Only a final scalar and its timing cross into the private Rule.
use super::*;
use crate::geist::media::{PulseUtterance, Spec};
use lince_laboratory::geist::control::{
    model::Model,
    scene::motion::Utterance,
};

pub(super) async fn audio(f: &mut Fixture, impulse: &Call, reference: &str) {
    let speaker = f.button(3).subject;
    let sound = Call {subject:speaker.clone(),part:vec!["media".into()],..desktop("event",Value::Null)};
    let score = f.record("confidence").await;
    let listener = f.link(impulse, "@confidence", ">=0.90").await;
    let mut gate = PulseUtterance::new(4).unwrap();
    let message = |id,score,is_final| Utterance {source_epoch:4,id,score,is_final,ended_ns:10};
    assert!(!gate.transcript(message(1,0.89,true),11,true));
    f.engine.append_user(&score,0.89).await.unwrap();
    assert!(f.engine.run_due_effects().await.unwrap().is_empty());
    assert!(!gate.transcript(message(2,0.9,false),12,true));
    assert!(gate.transcript(message(2,0.9,true),500_000_010,true));
    assert!(!gate.transcript(message(2,0.9,true),500_000_010,true));
    assert!(!gate.transcript(message(3,1.,true),500_000_011,true));
    assert!(!gate.transcript(message(4,1.,true),12,false));
    f.engine.append_user(&score,0.01).await.unwrap();
    let at_limit = f.consequence(&listener,impulse).await;
    assert_eq!(jump(&at_limit), reference);
    f.discard(&at_limit).await;
    f.engine.append_user(&score,-0.90).await.unwrap();
    assert!(f.engine.run_due_effects().await.unwrap().is_empty());

    let scalar = json!({"number":{"min":0,"max":1,"unit":"1"}});
    let mut graph = json!(nucleus::geist::graph::Graph::direct());
    graph["retain"] = json!(true);
    graph["trigger"] = json!({"source":"audio","event":"pulse","max_age_ms":500,
        "fields":{"score":scalar,"index":{"unsigned":{"min":0,"max":599}},
            "sequence":{"text":{"bytes":20}},"end_ns":{"text":{"bytes":20}},"final":"boolean"}});
    let binding = f.enable(json!({"name":"Publish a final request score","reads":{"audio":sound},
        "runtime":{"graph":graph},"actions":[{
            "when":{"read":"/event/payload/final"},
            "call":{"owner":"engine","version":1,"member":"set-quantity",
                "subject":score,"args":{"value":0.0}},
            "slots":{"/value":{"domain":scalar,"value":{"read":"/event/payload/score"}}}
        }]})).await;
    let spec = Spec {size:[32,16],frames:100,hidden:true,max_age_ms:500,..Spec::default()};
    let start = Call {subject:speaker.clone(),..desktop("media/start", json!(spec))};
    let before = events::latest(f.stage.w());
    let guard = f.owner(Intent::Check(start.clone())).await.unwrap();
    f.owner(apply(&start, guard["guard"].clone())).await.unwrap();
    let latest = tokio::time::timeout(Duration::from_secs(10),async {
        loop {
            f.stage.pump();
            let result = events::latest(f.stage.w());
            if result != before { break result; }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }).await.expect("No live generated audio decision");
    assert_eq!(latest[0]["status"],"committed","{latest}");
    assert_eq!(latest[0]["binding"],binding);
    let trace = f.ok(json!({"do":"replay","binding":binding,"ticket":latest[0]["ticket"]})).await;
    assert_eq!(trace["matches"],true);
    assert_eq!(trace["external_calls"],0);
    let event = &trace["trace"]["event"];
    let score = event["payload"]["score"].as_f64().unwrap();
    assert!((0.90..=1.).contains(&score));
    assert_eq!(event["payload"]["index"],30);
    assert_eq!(event["payload"]["final"],true);
    assert!(event["source"]["generation"].is_string());
    let delay = trace["trace"]["issued_at_ms"].as_i64().unwrap()-event["at_ms"].as_i64().unwrap();
    assert!((0..=500).contains(&delay));
    let generated = f.consequence(&listener,impulse).await;
    assert_eq!(jump(&generated),reference);
    f.discard(&generated).await;
    let retired = f.lease.emitter().capture(sound, event["source"].clone(), "pulse",
        event["payload"].clone()).unwrap();
    let stop = Call {subject:speaker,..desktop("media/stop", Value::Null)};
    let guard = f.owner(Intent::Check(stop.clone())).await.unwrap();
    f.owner(apply(&stop, guard["guard"].clone())).await.unwrap();
    assert!(f.deliver(retired).await[0]["refused"].is_string());
    assert!(f.engine.run_due_effects().await.unwrap().is_empty());
    let history = f.ok(json!({"do":"history","binding":listener})).await;
    assert_eq!(history.as_array().unwrap().len(),2);
    Box::pin(personalities(f,score)).await;
}

async fn personalities(f: &mut Fixture, score: f64) {
    // The same two utterances and overhead clearances enter both policies.
    // Each instance owns its own history. A retained sample is a scalar.
    for (first,later) in [(12.,9.), (6.,3.)] {
        let policy = Model::rule(&format!(
            "m0=m0+1; if(x0>=0.9, min(if(m0==1,{first},{later}),12*sqrt(2*9.81*max(0,x1-0.003))),0)"
        ),2,1).unwrap();
        let mut model = policy.prepare().unwrap();
        for (request, clearance) in [0.12,0.12,0.015,0.002].into_iter().enumerate() {
            let mut output = [0.];
            model.infer(&[score,clearance],&mut output).unwrap();
            let impulse = output[0];
            if request==3 {
                assert_eq!(impulse,0.);
                continue;
            }
            let expected: f64 = if request==0 { first } else { later };
            assert!((impulse-expected.min(12.*(2.*9.81*(clearance-0.003)).sqrt())).abs()<1e-6);
            let mut call = f.motion(&f.chair,Some(impulse));
            call.args["settings"]["program"]["obstacles"] = json!([
                {"min_m":[-1,-1,1.+clearance],"max_m":[1,1,1.1+clearance]}
            ]);
            let saved = f.enable(json!({"name":"Limited response","reads":{},
                "runtime":"rule","actions":[{"call":call}]})).await;
            f.ok(json!({"do":"invoke","binding":saved,"ticket":"authorized"})).await;
            let trace = f.replay(&saved,"authorized",&call).await;
            let report = &trace["effects"][0]["outcome"]["comparison"]["motion"]["motions"][0];
            assert_eq!(report["accepted"],1);
            assert_eq!(report["impulse_ns"][2],impulse);
            let apex = report["peak_z_m"].as_f64().unwrap();
            assert!(apex>1. && apex<1.+clearance);
            f.discard(&trace).await;
        }
    }
}
