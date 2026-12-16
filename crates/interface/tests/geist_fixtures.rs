//! One pinned UTF-8 index, two readers. Data stays outside the runtime.
//! Bind aliases only after every reference and content digest is admitted.
use engine::{Engine, geist::{Intent, Owner}};
use nucleus::geist::{graph::{self, Snapshot}, stream::{Format, Reference, boundary}};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::{Arc,Mutex}};
#[path = "geist_fixtures/mounted.rs"]
mod mounted;

macro_rules! fixture {
    ($p:literal) => { include_bytes!(concat!("../../laboratory/tests/fixtures/geist/", $p)) };
}

fn decode(index: &Value) -> Result<BTreeMap<&'static str,Value>,String> {
    let files: [(&str, &str, u32, &[u8]); 7] = [
        ("scenes","../v1/manifest.json",1,fixture!("v1/manifest.json")),
        ("die","../v1/die-neck.json",1,fixture!("v1/die-neck.json")),
        ("wind","../v1/wind-live.json",1,fixture!("v1/wind-live.json")),
        ("denied","../v1/wind-refused.json",1,fixture!("v1/wind-refused.json")),
        ("binding","connection.json",2,fixture!("v2/connection.json")),
        ("media","stream.json",2,fixture!("v2/stream.json")),
        ("script","scripted.json",2,fixture!("v2/scripted.json")),
    ];
    let rows = index["files"].as_array().ok_or("Missing files")?;
    if rows.len()!=files.len() || index["version"]!=2 || index["encoder"]!="geist-fixture-utf8-2"
        || index["hash"]!="blake3" || index["order"]!=json!(["id","path","version","bytes","digest"]) {
        return Err("Wrong fixture revision".into());
    }
    let mut values = BTreeMap::new();
    for ((id,path,version,bytes),row) in files.into_iter().zip(rows) {
        if bytes.is_empty() || bytes.len()>65536 || row != &json!({
            "id":id,"path":path,"version":version,"bytes":bytes.len(),
            "digest":blake3::hash(bytes).to_hex().to_string()
        }) { return Err(format!("Unexpected fixture bytes at {id}")); }
        values.insert(id,graph::decode(bytes)?);
    }
    let script=&values["script"];
    if values["scenes"]["version"] != 1 || values["scenes"]["encoder"] != "geist-json-1"
        || script["version"] != 2 || script["legacy"] != "scenes"
        || script["connection"] != "binding" || script["stream"] != "media"
        || values["media"]["version"] != 2 || values["media"]["kind"] != "generated" {
        return Err("Unsupported fixture dependency".into());
    }
    Ok(values)
}

#[test]
fn pinned_v1_and_v2_inputs_include_refused_layouts_and_hash_failures() {
    let original=graph::decode(fixture!("v2/manifest.json")).unwrap();
    let inputs=decode(&original).unwrap();
    assert_eq!(inputs["scenes"]["visit"]["arrivals_ns"],json!(["2700000000","3150000000"]));
    assert!(inputs["die"]["Assembly"]["layout"].is_object());
    assert_ne!(inputs["wind"],inputs["denied"]);
    for key in ["digest","version","path","bytes","id"] {
        let mut changed=original.clone();
        changed["files"][0][key]=Value::Null;
        assert!(decode(&changed).is_err(),"{key}");
    }
    assert!(graph::decode(br#"{"version":1,"version":2}"#).is_err());
    assert!(graph::decode(br#"{"n":-1e999}"#).is_err());
    let media=&inputs["media"];
    let r:Reference=serde_json::from_value(media["sample"].clone()).unwrap();
    r.validate().unwrap();
    assert_eq!(r.format.layout().unwrap(),media["sample_bytes"].as_u64().unwrap() as usize);
    let fps=media["fps"].as_u64().unwrap();
    let edges=media["expected_pulses"].as_array().unwrap();
    let ends=edges.iter().map(|k| boundary(k.as_u64().unwrap()+1,1_000_000_000,fps)
        .unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(json!(ends),media["expected_end_ns"]);
    assert_eq!(r.interval.end_ns.to_string(),ends[0]);
    let mut late=media["sample"].clone();
    late["interval"]["end_ns"]=json!("18446744073709551616");
    assert!(serde_json::from_value::<Reference>(late).is_err());
    for raw in media["refused"].as_array().unwrap() {
        let format:Format=serde_json::from_value(raw.clone()).unwrap();
        assert!(format.layout().is_err());
    }
}

#[derive(Default)]
struct Hoist(Mutex<Vec<f64>>);

#[async_trait::async_trait]
impl Owner for Hoist {
    async fn handle(&self, actor:Option<&str>, intent:Intent) -> Result<Value,String> {
        assert!(actor.is_none());
        match intent {
            Intent::Describe(_) => Ok(json!({"version":1,"members":["raise"],"reads":["event"]})),
            Intent::Discover(_) => Ok(json!({"subjects":["private-a"]})),
            Intent::Read(call) if call==mounted::source() => Ok(mounted::guard()),
            Intent::Check(call) if call.subject=="private-a" && call.member=="raise"
                && call.version==1 => Ok(json!({"guard":1,"review":false})),
            Intent::Apply {call,guard,..} if call.subject=="private-a" && guard==1
                && call.member=="raise" && call.version==1 => {
                let distance=call.args["distance"].as_f64().ok_or("Missing stroke")?;
                if !(0.0..=0.5).contains(&distance) { return Err("Out of range".into()); }
                let mut applied=self.0.lock().unwrap();
                if applied.len()>=2 { return Err("Action budget exhausted".into()); }
                applied.push(distance);
                Ok(json!({"height_m":applied.iter().sum::<f64>()}))
            }
            Intent::Release(_) => Ok(Value::Null),
            _ => Err("Unsupported owner command".into()),
        }
    }
}

async fn run(engine:&Engine, args:Value) -> Value {
    engine.geist(None,serde_json::from_value(args).unwrap()).await.unwrap()
}

fn number(v:&Value) -> u64 {
    let n=v.as_str().unwrap().parse::<u64>().unwrap();
    assert_eq!(v.as_str().unwrap(),n.to_string());
    n
}

#[tokio::test]
async fn post_install_control_replays_timed_steps_through_a_new_headless_owner() {
    let data=decode(&graph::decode(fixture!("v2/manifest.json")).unwrap()).unwrap();
    let story=&data["script"];
    let alias=&story["aliases"][0];
    let draft=graph::import(fixture!("v2/connection.json")).unwrap();
    assert_eq!(story["seed"],data["scenes"]["seed"]);
    assert_eq!(draft.actions[0].call.subject,alias["subject"].as_str().unwrap());
    assert_eq!(draft.actions[0].call.member,story["schema"]["action"]["member"].as_str().unwrap());
    assert_eq!(draft.actions[0].call.owner,alias["owner"].as_str().unwrap());
    let events=story["events"].as_array().unwrap();
    assert_eq!(events.len() as u64,story["experiment"]["max_events"].as_u64().unwrap());
    let engine=Arc::new(Engine::open_memory().await.unwrap());
    let dir=tempfile::tempdir().unwrap();
    cell::geist::install(&engine,"private".into(),dir.path().to_owned()).unwrap();
    let owner=Arc::new(Hoist::default());
    let lease=engine.behaviors.attach("hoist".into(),owner.clone()).unwrap();
    // The simulation clock gates the event before admission. The headless
    // binding receives only admitted payloads and repeats the same conversion.
    let mut live=data["binding"].clone();
    // The fixture's 20 ms simulation limit is checked above the live Rule.
    // Leave the real owner time for durable receipts on shared CI machines.
    live["budget_ms"]=json!(15000);
    live["runtime"]["graph"]["retain"]=json!(true);
    live["actions"][0]["call"]["subject"]=alias["instance"].clone();
    live["runtime"]["graph"]["nodes"]["rack"]["inputs"]["source"]
        .as_object_mut().unwrap().remove("timing");
    let saved=run(&engine,json!({"do":"install","draft":live})).await;
    let binding=&saved["binding"];
    run(&engine,json!({"do":"change","binding":binding,"change":"enable"})).await;
    let initial=&story["initial"];
    let mut committed=BTreeMap::new();
    let mut trace=Vec::new();
    for e in events {
        let now=number(&e["at_ns"]);
        let id=number(&e["id"]);
        let event=json!({"stroke":{"clock":"simulation","validity":"present","payload":e["mm"],
            "interval":{"epoch":initial["epoch"],"start_ns":e["end_ns"],"end_ns":e["end_ns"],"uncertainty_ns":"0"}}});
        let s=Snapshot { event, clock:"simulation".into(), epoch:number(&initial["epoch"]),
            now_ns:now,..Default::default() };
        let result=graph::rehearse(&draft,s);
        let decision=if e["generation"]!=initial["generation"] {
            "retired"
        } else if let Ok(step)=result {
            assert_eq!(step["external_calls"],0);
            let action=&step["decision"]["actions"][0][0];
            assert_eq!(action["subject"],alias["subject"]);
            let input=json!({"do":"invoke","binding":binding,"ticket":format!("step-{id}"),
                             "event":{"stroke":e["mm"]}});
            if let Some(old)=committed.get(&id) {
                assert_eq!(&run(&engine,input).await,old);
                "replay"
            } else if committed.len() as u64 >= story["experiment"]["max_steps"].as_u64().unwrap() {
                "budget"
            } else {
                let receipt=run(&engine,input).await;
                assert_eq!(receipt["status"],"committed","{receipt}");
                let applied=owner.0.lock().unwrap().last().copied().unwrap();
                assert_eq!(action["args"]["distance"],applied);
                trace.push(json!([e["id"],e["at_ns"],applied]));
                committed.insert(id,receipt);
                "apply"
            }
        } else if now-number(&e["end_ns"]) > 20_000_000 {
            "expired"
        } else if !e["mm"].is_number() {
            "malformed"
        } else if e["mm"].as_f64().unwrap()>500.0 {
            "range"
        } else { panic!("Unexpected refusal at {id}") };
        assert_eq!(decision,e["decision"].as_str().unwrap());
    }
    assert_eq!(json!(trace),story["receipts"]);
    let state=owner.0.lock().unwrap().clone();
    assert_eq!(state.len() as u64,story["final"]["effects"].as_u64().unwrap());
    let height=initial["height_m"].as_f64().unwrap()+state.iter().sum::<f64>();
    let expected=story["final"]["height_m"].as_f64().unwrap();
    let tolerance=&story["measurements"]["height_m"];
    let absolute=(height-expected).abs();
    let relative=absolute/expected.abs();
    assert!(absolute<=tolerance["absolute"].as_f64().unwrap()
        && relative<=tolerance["relative"].as_f64().unwrap());
    run(&engine,json!({"do":"change","binding":binding,"change":"release"})).await;
    drop(lease);
    assert!(engine.behaviors.owner("hoist").is_err());
    println!("GEIST_FIXTURE {}",json!({"id":story["id"],"trace":trace,"expected":expected,
        "measured":height,"absolute_error":absolute,"relative_error":relative,"tolerance":tolerance,
        "binding":graph::signature(&draft).unwrap(),"index_blake3":blake3::hash(
            fixture!("v2/manifest.json")).to_hex().to_string()}));
}
