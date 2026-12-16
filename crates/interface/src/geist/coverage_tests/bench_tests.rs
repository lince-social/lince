//! Exercise the mounted joint through the registered desktop owner. The
//! journal, Record binding and drive belong to this placement alone.
use super::*;
use crate::driver::{bench_castle, joint};
use lince_content::{rows::Role, vocab::{Lod, Mods}};
use lince_journal::model::ModelStore;
use lince_scene::{doc::relation, ids::RecordId};

#[cfg(unix)]
mod carriage;

struct Bench {
    engine: Arc<engine::Engine>,
    stage: StageDouble,
    subject: String,
}

fn proof(value: &Value, refusal: &str) -> Value {
    json!({"kind":"mounted constrained joint","refusal":refusal,
        "receipt":nucleus::json::sha256_hex(value).unwrap()})
}

impl Bench {
    fn call(&self, member: &str, args: Value) -> Call {
        let mut call = desktop(member, args);
        call.subject = self.subject.clone();
        call
    }

    async fn send(&mut self, intent: Intent) -> Result<Value, String> {
        let engine = &self.engine;
        let work = async {
            match intent {
                // Membership projection belongs to Cell. No direct injection of a
                // permitted Record set into the mounted owner, even in the test.
                Intent::Read(call) => engine.geist(None, Request::Read {call})
                    .await.map_err(|e| e.to_string()),
                other => engine.behaviors.owner("desktop").unwrap().handle(None, other).await,
            }
        };
        tokio::pin!(work);
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = tokio::time::sleep(Duration::from_millis(1)) => { self.stage.pump(); }
            }
        }
    }

    async fn read(&mut self, member: &str, args: Value) -> Value {
        self.send(Intent::Read(self.call(member, args))).await
            .unwrap_or_else(|e| panic!("{member} read failed: {e}"))
    }

    async fn publish(&mut self, member: &str, args: Value) -> Value {
        let call = self.call(member, args);
        let check = Intent::Check(call.clone());
        let offer = self.send(check.clone()).await
            .unwrap_or_else(|e| panic!("{member} check failed: {e}"));
        assert_eq!(offer["review"], matches!(member, "bench/keep" | "bench/undo"));
        let mut invalid = offer["guard"].clone();
        invalid["instance"] = json!("replaced");
        assert!(self.send(apply(&call, invalid)).await.is_err());
        // A refused attempt cannot advance the journal or replace the candidate.
        assert_eq!(self.send(check).await.unwrap(), offer);
        let result = self.send(apply(&call, offer["guard"].clone())).await
            .unwrap_or_else(|e| panic!("{member} apply failed: {e}"));
        assert_eq!(result["owner"], "desktop");
        assert_eq!(result["ticket"], "private");
        result["outcome"].clone()
    }

    async fn position(&mut self) -> Value {
        let state = self.read("bench/position", json!({"selection":"Carriage","axis":0})).await;
        assert_eq!(state["valid"], true);
        assert_eq!(state["source"], "committed");
        assert_eq!(state["unit"], "m");
        state
    }

    async fn discard(&mut self, candidate: &Value) -> Value {
        assert!(candidate.is_string());
        let args = json!({"candidate":candidate});
        let outcome = self.publish("bench/release", args.clone()).await;
        assert_eq!(outcome["released"], true);
        assert!(self.send(Intent::Check(self.call("bench/release", args))).await.is_err());
        assert!(self.position().await["guard"]["candidate"].is_null());
        outcome
    }
}

async fn groups(b: &mut Bench, record: &str, base: &str, cases: &mut Cases) {
    for (name, selector, expected) in [
        ("all", json!("all"), vec!["Arm","Base","Carriage"]),
        ("none", json!("none"), vec![]),
        ("named", json!({"named":"ARM"}), vec!["Arm"]),
        ("occurrence", json!({"occurrence":base}), vec!["Base"]),
        ("record", json!({"record":record}), vec!["Base"]),
        ("query", json!("query"), vec!["Base"]),
        ("group", json!({"group":"support"}), vec!["Base"]),
        ("any", json!({"any":[{"named":"Arm"},{"named":"Carriage"},{"named":"Arm"}]}),
            vec!["Arm","Carriage"]),
        ("every", json!({"every":["all",{"named":"Arm"}]}), vec!["Arm"]),
        ("except", json!({"except":["all",{"group":"support"}]}), vec!["Arm","Carriage"]),
    ] {
        let mut args = json!({"group":{"id":name,"listed":selector,
            "definitions":{"support":{"named":"Base"}}}});
        if name == "query" {
            args["subscription"] = json!({"query":{"source":"record"},"capacity":4095});
        }
        let data = b.read("bench/group", args.clone()).await;
        assert_eq!(data["complete"], true);
        assert_eq!(data["count"], expected.len());
        let members = data["members"].as_array().unwrap();
        let mut actual: Vec<_> = members.iter().map(|m| m["name"].as_str().unwrap()).collect();
        actual.sort_unstable();
        assert_eq!(actual, expected, "selector {name}");
        if matches!(name, "record" | "query") {
            assert_eq!(members[0]["record"], record);
            assert_eq!(members[0]["occurrence"], base);
        }
        let mut bad = args.clone();
        let reason = if name == "query" {
            bad["_records"] = json!([record]);
            "caller supplied an authenticated membership set"
        } else {
            bad["group"]["excluded"] = json!({"group":"missing"});
            "missing nested exclusion"
        };
        assert!(b.send(Intent::Read(b.call("bench/group", bad))).await.is_err());
        let again = b.read("bench/group", args).await;
        assert_eq!(again["set_revision"], data["set_revision"]);
        assert_eq!(again["members"], data["members"]);
        cases.save("group-selectors", name, proof(&data, reason));
        if name == "all" {
            cases.save("desktop-reads", "bench/group", proof(&data, reason));
        }
    }

    let mut action = json!({"group":{"id":"moving","listed":"all"},"periods":10,
        "effect":{"add_momentum":{"impulse_ns":[0.1,0,0]}}});
    // Arm and Carriage have joints. A mixed group must not move even its free Base.
    assert!(b.send(Intent::Check(b.call("bench/group", action.clone()))).await.is_err());
    action["group"]["listed"] = json!({"named":"Base"});
    let group = b.publish("bench/group", action).await;
    assert_eq!(group["group"]["count"], 1);
    assert_eq!(group["group"]["members"][0]["occurrence"], base);
    assert_eq!(group["keep"]["group_query_required"], true);
    let samples = group["comparison"]["samples"].as_array().unwrap();
    let last = samples.last().unwrap();
    assert!(last[0]["xyz_m"][0].as_f64().unwrap() > 0.);
    assert_eq!(last[1]["xyz_m"], samples[0][1]["xyz_m"]);
    assert_eq!(group["comparison"]["motion"]["motions"][0]["accepted"], 1);
    let keep = b.call("bench/keep", json!({"candidate":group["candidate"]}));
    assert!(b.send(Intent::Check(keep)).await.is_err());
    let release = b.discard(&group["candidate"]).await;
    cases.save("bench", "bench/release", proof(&release, "already discarded candidate"));
    let receipt = proof(&group, "constrained group member or missing membership recheck");
    cases.save("bench", "bench/group", receipt.clone());
    cases.save("motions", "add_momentum", receipt);
}

async fn move_object(b: &mut Bench, cases: &mut Cases) {
    let mut args = json!({"selection":"Base","simulate":true,"period_ns":20000000,"periods":10,
        "settings":{"program":{"cues":[{"id":1,"selection":0,"at_ns":0,"operation":{
            "move_object":{"coordinates_m":[0.1,0,0],"axis":[0,0,1],"angle_rad":0.2,
                "duration_ns":400000000,"relative":true}}}]}}});
    assert!(b.send(Intent::Check(b.call("bench/motion", args.clone()))).await.is_err());
    args["periods"] = json!(25);
    let motion = b.publish("bench/motion", args).await;
    let report = &motion["comparison"]["motion"]["motions"][0];
    assert_eq!(report["accepted"], 1);
    assert!((report["accumulated_turn_rad"].as_f64().unwrap() - 0.2).abs() < 1e-6);
    let samples = motion["comparison"]["samples"].as_array().unwrap();
    let last = samples.last().unwrap();
    assert!((last[0]["xyz_m"][0].as_f64().unwrap() - 0.1).abs() < 1e-6);
    assert_eq!(last[1]["xyz_m"], samples[0][1]["xyz_m"]);
    b.discard(&motion["candidate"]).await;
    let receipt = proof(&motion, "requested motion longer than the simulation");
    cases.save("bench", "bench/motion", receipt.clone());
    cases.save("motions", "move_object", receipt);
}

async fn carriage(b: &mut Bench, cases: &mut Cases) {
    let offer = b.read("bench", json!({"selection":"Carriage"})).await;
    let target = &offer["selection"][0]["target"];
    assert!(target.as_str().unwrap().starts_with('@'));
    let port = offer["selection"][0]["axes"][0]["effort"].as_u64().unwrap() as usize;
    assert_eq!(offer["physical"]["schema"]["outputs"][port]["unit"], "N");
    let missing = b.call("bench", json!({"selection":"Unknown"}));
    assert!(b.send(Intent::Read(missing)).await.is_err());
    cases.save("desktop-reads", "bench", proof(&offer, "unknown occurrence"));
    let invalid = b.read("bench/position", json!({"selection":"Carriage","axis":99})).await;
    assert_eq!(invalid["valid"], false);
    assert!(invalid["position_m"].is_null());
    let initial = b.position().await;
    assert_eq!(initial["position_m"], 0.2);
    cases.save("desktop-reads", "bench/position", proof(&initial, "unknown axis has no reading"));

    let preview = b.publish("bench/preview", json!({"selection":target,"pin":offer["pin"],
        "simulate":true,"period_ns":20000000,"periods":25,"drive":[{"port":port,"value":0.25}]})).await;
    let pair = preview["comparison"]["samples"].as_array().unwrap().last().unwrap();
    assert!(pair[0]["joint"].as_f64().unwrap() > 0.2);
    assert_eq!(pair[1]["joint"], 0.2);
    assert_eq!(b.position().await["position_m"], initial["position_m"]);
    cases.save("bench", "bench/preview", proof(&preview, "superseded placement guard"));
    let args = json!({"candidate":preview["candidate"]});
    let kept = b.publish("bench/keep", args.clone()).await;
    assert!(kept["receipt"].is_number());
    let saved = b.position().await;
    assert!((saved["position_m"].as_f64().unwrap()-pair[0]["joint"].as_f64().unwrap()).abs() < 1e-6);
    assert!(b.send(Intent::Check(b.call("bench/keep", args))).await.is_err());
    cases.save("bench", "bench/keep", proof(&kept, "already kept candidate"));
    let undo = b.publish("bench/undo", Value::Null).await;
    assert_ne!(undo["receipt"], kept["receipt"]);
    assert_eq!(b.position().await["position_m"], initial["position_m"]);
    cases.save("bench", "bench/undo", proof(&undo, "superseded placement guard"));

    let args = json!({"selection":"Carriage","axis":0,"position_m":0.8,"duration_ns":2000000000});
    assert!(b.send(Intent::Check(b.call("bench/target", args.clone()))).await.is_err());
    attach_drive(b);
    let rail = b.position().await;
    assert_eq!(rail["drive"]["member"], "bench/target");
    let simulation = b.publish("bench/target", args).await;
    let tracking = &simulation["tracking"];
    assert_eq!(tracking["drive"], rail["drive"]["id"]);
    assert_eq!(tracking["requested_m"], 0.8);
    assert!(tracking["error_m"].as_f64().unwrap().abs() < 0.005);
    assert_eq!(b.position().await["position_m"], initial["position_m"]);
    b.discard(&simulation["candidate"]).await;
    let receipt = proof(&simulation, "missing local rail drive");
    cases.save("bench", "bench/target", receipt.clone());
    cases.save("motions", "target", receipt);
}

fn attach_drive(b: &mut Bench) {
    b.stage.click(Role::TextInput, "Scene selection").unwrap();
    b.stage.press_key('a' as u32, Mods(Mods::CTRL));
    b.stage.text("Carriage");
    b.stage.click(Role::Button, "Attach rail drive").unwrap();
    b.stage.pump();
}

async fn mount(
    root: &std::path::Path, engine: Arc<engine::Engine>,
) -> (Bench, Lease, String, String) {
    let uid = engine.act(engine::actions::Action::CreateRecord {
        slug: None, kind: nucleus::RecordKind::Plain, head: "Base".into(),
        body: String::new(), quantity: 1.,
    }, None).await.unwrap().created.unwrap();
    let pid = Pid::generate();
    let (mut doc, ids) = relation::arm_mechanism();
    let record = RecordId(uid.strip_prefix("r_").and_then(Pid::from_ulid).unwrap());
    doc.placements.get_mut(&ids.base).unwrap().record = Some(record);
    let path = root.join("workspace-joint").join(pid.to_string());
    drop(ModelStore::create_dir(&path, doc).unwrap());

    let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1720.,8192.]);
    let lease = attach(&engine, stage.w().poster(), true).unwrap();
    bench_castle::install(stage.w(), root);
    crate::areas::placed(stage.w(), 1, pid);
    assert!(joint::declare(stage.w(), 1, joint::KIND, joint::TITLE, &[], pid, 0));
    stage.place(1, [0.,0.], [1600.,7900.], Lod::Live);
    stage.attach();
    (Bench {engine, stage, subject:pid.ulid()}, lease, uid, ids.base.pid().ulid())
}

pub(super) async fn exercise(cases: &mut Cases) {
    let root = tempfile::tempdir().unwrap();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    cell::geist::install(&engine, "private".into(), root.path().to_owned()).unwrap();
    let (mut b, _lease, uid, base) = mount(root.path(), engine).await;
    Box::pin(groups(&mut b, &uid, &base, cases)).await;
    Box::pin(move_object(&mut b, cases)).await;
    Box::pin(carriage(&mut b, cases)).await;
}
