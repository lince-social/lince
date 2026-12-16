//! The source is the real Square worker with generated stereo pulses.
//! Only a final scalar and its timing cross into the private Rule.
use super::*;
use crate::geist::media::{PulseUtterance, Spec};
use lince_laboratory::geist::control::{
    model::Model,
    scene::motion::Utterance,
};

async fn generated_event(f: &mut Fixture, start: &Call) -> Value {
    let before = events::latest(f.stage.w());
    let guard = f.owner(Intent::Check(start.clone())).await.unwrap();
    f.owner(apply(start,guard["guard"].clone())).await.unwrap();
    let receipt = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            f.stage.pump();
            let observed = events::latest(f.stage.w());
            if observed != before { break observed; }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }).await.expect("No live generated audio decision");
    assert_eq!(receipt[0]["status"],"committed","{receipt}");
    assert_eq!(receipt.as_array().unwrap().len(),1);
    receipt[0].clone()
}

async fn stop_source(f: &mut Fixture, stop: &Call) {
    let guard = f.owner(Intent::Check(stop.clone())).await.unwrap();
    f.owner(apply(stop,guard["guard"].clone())).await.unwrap();
}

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
    let latest = generated_event(f, &start).await;
    assert_eq!(latest["binding"],binding);
    let trace = f.ok(json!({"do":"replay","binding":binding,"ticket":latest["ticket"]})).await;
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
    let retired = f.lease.emitter().capture(sound.clone(), event["source"].clone(), "pulse",
        event["payload"].clone()).unwrap();
    let stop = Call {subject:speaker,..desktop("media/stop", Value::Null)};
    stop_source(f, &stop).await;
    assert!(f.deliver(retired).await[0]["refused"].is_string());
    assert!(f.engine.run_due_effects().await.unwrap().is_empty());
    let history = f.ok(json!({"do":"history","binding":listener})).await;
    assert_eq!(history.as_array().unwrap().len(),2);
    f.ok(json!({"do":"change","change":"release","binding":binding})).await;

    // An event condition has an identity even when the scalar did not
    // change. Two independent recordings restart their sequence at zero.
    // Each should produce one distinct, replayable effect on the same part.
    let direct = f.enable(json!({"name":"Respond once per final utterance","reads":{"audio":sound},
        "runtime":{"graph":graph},"actions":[{"call":impulse,"when":{"all":[
            {"read":"/event/payload/final"},
            {"not":{"less":[{"read":"/event/payload/score"},{"literal":0.90}]}}
        ]}}]})).await;
    let mut generations = std::collections::BTreeSet::new();
    let mut tickets = std::collections::BTreeSet::new();
    for _ in 0..2 {
        let next = generated_event(f,&start).await;
        assert_eq!(next["binding"],direct);
        let ticket = next["ticket"].as_str().unwrap();
        assert!(tickets.insert(ticket.to_owned()));
        let trace = f.replay(&direct,ticket,impulse).await;
        let observed = &trace["event"];
        assert!(generations.insert(observed["source"]["generation"].as_str().unwrap().to_owned()));
        assert_eq!(observed["payload"]["sequence"],event["payload"]["sequence"]);
        assert_eq!(observed["payload"]["score"],event["payload"]["score"]);
        assert_eq!(jump(&trace),reference);
        f.discard(&trace).await;
        stop_source(f,&stop).await;
        // Replaying the retained decision after source revocation must
        // reproduce the same receipt without reactivating the owner.
        assert_eq!(f.replay(&direct,ticket,impulse).await,trace);
        assert!(f.owner(Intent::Check(impulse.clone())).await.is_ok());
    }
    let history = f.ok(json!({"do":"history","binding":direct})).await;
    assert_eq!(history.as_array().unwrap().len(),2);
    f.ok(json!({"do":"change","change":"release","binding":direct})).await;
    #[cfg(unix)]
    Box::pin(personalities(f,score)).await;
}

#[cfg(unix)]
async fn personalities(f: &mut Fixture, score: f64) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let read = Call { subject:f.bench.clone(),
        ..desktop("bench",json!({"selection":f.chair})) };
    let live = f.owner(Intent::Read(read.clone())).await.unwrap();
    let vertical = &live["selection"][0]["axes"][2];
    assert_eq!(vertical["free_body"],true);
    let channel = |name: &str| {
        let slot = vertical[name].as_u64().unwrap();
        json!({"read":format!("/reads/chair/physical/values/{slot}")})
    };
    let domain = json!({"number":{"unit":"N·s","min":0,"max":12}});
    let pointer = "/settings/program/cues/0/operation/add_momentum/impulse_ns/2";
    for (name,first,later) in [("playful",12.,9.),("cautious",6.,3.)] {
        let socket = f._root.path().join(name);
        let server = tokio::net::UnixListener::bind(&socket).unwrap();
        f.ok(json!({"do":"provider","name":name,"socket":socket})).await;
        let mut model = Model::rule(&format!(
            "m0=m0+1; if(x0>=0.9 && abs(x1-1)<0.0001 && abs(x2)<0.0001, \
             min(if(m0==1,{first},{later}),12*sqrt(2*9.81*max(0,x3-0.003))),0)"
        ),4,1).unwrap().prepare().unwrap();
        let mut authored = None;
        let mut prior = None;
        for (request,clearance) in [0.12f64,0.12,0.015,0.002,0.12].into_iter().enumerate() {
            // The first two utterances use one installation. Only changing
            // the obstacle requires another reviewed motion prescription.
            let mut call = f.motion(&f.chair,Some(0.1));
            call.args["settings"]["program"]["obstacles"] = json!([
                {"min_m":[-1,-1,1.+clearance],"max_m":[1,1,1.1+clearance]}
            ]);
            if prior != Some(clearance) {
                prior = Some(clearance);
                let draft = json!({
                    "name":name,"reads":{"chair":read},
                    "runtime":{"structured":{"provider":name,"inputs":{
                        "score":{"read":"/event/score"},"height":channel("position"),
                        "speed":channel("rate"),"ceiling":{"literal":1.+clearance}
                    },"outputs":{"impulse":domain}}},
                    "actions":[{"call":call,"when":{"less":[{"literal":0},{"read":"/model/impulse"}]},
                        "slots":{(pointer):{"domain":domain,"value":{"read":"/model/impulse"}}}}]
                });
                authored = Some(f.enable(draft).await);
            }
            let binding = authored.as_ref().unwrap();
            let ticket = format!("{name}-request-{request}");
            let event = json!({"score":score,"utterance":ticket,"private":"omit"});
            let invoke = json!({"do":"invoke","binding":binding,"ticket":ticket,"event":event});
            let response = async {
                let (mut stream,_) = server.accept().await.unwrap();
                let count = stream.read_u32().await.unwrap() as usize;
                assert!(count<4096);
                let mut bytes = vec![0;count];
                stream.read_exact(&mut bytes).await.unwrap();
                let packet: Value = serde_json::from_slice(&bytes).unwrap();
                let input = &packet["inputs"];
                assert_eq!(*input,json!({"score":score,"height":1.0,"speed":0.0,"ceiling":1.+clearance}));
                assert!(!packet.to_string().contains("omit"));
                let height = input["height"].as_f64().unwrap();
                let room = input["ceiling"].as_f64().unwrap() - height;
                let mut y = [0.];
                model.infer(&[input["score"].as_f64().unwrap(),height,
                    input["speed"].as_f64().unwrap(),room],&mut y).unwrap();
                let expected: f64 = if request==0 { first } else { later };
                assert!((y[0]-expected.min(12.*(2.*9.81*(clearance-0.003).max(0.)).sqrt())).abs()<1e-6);
                // A malformed peer must never bypass the action grant.
                if request==4 { y[0]=12.1; }
                let bytes = serde_json::to_vec(&json!({"version":1,"nonce":packet["nonce"],
                    "outputs":{"impulse":y[0]}})).unwrap();
                stream.write_u32(bytes.len() as u32).await.unwrap();
                stream.write_all(&bytes).await.unwrap();
                y[0]
            };
            let (result,impulse) = tokio::join!(f.request(invoke.clone()),
                tokio::time::timeout(Duration::from_secs(20), response));
            if request==4 {
                assert_eq!(impulse.unwrap(),12.1);
                assert!(result.unwrap_err().contains("invalid values"));
                break;
            }
            let receipt = result.unwrap();
            let impulse = impulse.unwrap();
            if request==3 {
                assert_eq!(receipt["status"],"passed");
                assert_eq!(impulse,0.);
                assert_eq!(receipt["effects"],json!([]));
                continue;
            }
            assert_eq!(receipt["status"],"committed");
            *call.args.pointer_mut(pointer).unwrap() = json!(impulse);
            let trace = f.replay(binding,&ticket,&call).await;
            let report = &trace["effects"][0]["outcome"]["comparison"]["motion"]["motions"][0];
            assert_eq!(report["accepted"],1);
            assert_eq!(report["impulse_ns"][2],impulse);
            let apex = report["peak_z_m"].as_f64().unwrap();
            assert!(apex>1. && apex<1.+clearance);
            if request==0 {
                let retry = f.ok(invoke).await;
                assert_eq!(retry["ticket"],trace["ticket"]);
                assert_eq!(retry["effects"],trace["effects"]);
            }
            f.discard(&trace).await;
        }
        f.ok(json!({"do":"provider","name":name,"socket":null})).await;
        let stale = f.request(json!({"do":"invoke","binding":authored,"ticket":"revoked",
            "event":{"score":score}})).await;
        assert!(stale.is_err());
    }
}
