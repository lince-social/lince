//! Real model tasks through the Cell. Rejections keep the same operation and
//! change one part of its contract. Each success is checked against its
//! expected result, including persisted artifacts and independent replay.
use super::*;
use lince_laboratory::geist::{
    control::{model::Model,project::Project,train::Config,trial::World,
        worker::campaign,forecast::Reference},
    worker::Subject,
};
use management::Receipts;

struct Suite<'a> {
    engine: &'a Engine,
    out: &'a mut Receipts,
}

impl Suite<'_> {
    async fn exercise(&mut self, member:&str, task:Value, change:&str, invalid:Value, reason:&str) -> Value {
        assert!(task.get(member).is_some(),"{member}");
        let mut rejected=task.clone();
        *rejected.pointer_mut(change).unwrap_or_else(||panic!("Missing {member} field {change}"))=invalid;
        let bad:Request=serde_json::from_value(json!({"do":"model","task":rejected})).unwrap();
        assert!(self.engine.geist(None,bad).await.is_err(),"{member} accepted {reason}");
        let result=send(self.engine,json!({"do":"model","task":task})).await
            .unwrap_or_else(|why|panic!("{member} refused: {why}"));
        assert!(!result.is_null(),"{member} returned no result");
        let receipt=json!({"kind":"private Cell model","refusal":reason,
            "digest":nucleus::json::sha256_hex(&result).unwrap()});
        assert!(self.out.insert(format!("model/{member}"),receipt).is_none());
        result
    }
}

fn config() -> Config {
    Config {epochs:1,hidden:vec![4],batch:4,episodes:2,population:4,..Default::default()}
}

fn hinge() -> Project {
    let mut p=Project::new(World::default()).unwrap();
    p.problem.goal.horizon=8;
    p.assign(config()).unwrap();
    p.install(Model::rule("-0.25*x0 - 0.1*x1",2,1).unwrap(),"Bench controller".into()).unwrap();
    p
}

fn transfer() -> Value {
    json!({"tick_ns":1_000_000,"observed_latency_ns":1000,"authorized_latency_ns":100000})
}

async fn artifacts(s:&mut Suite<'_>) {
    let src=Model::rule("0.5*x0",1,1).unwrap();
    let packaged=String::from_utf8(src.bytes().unwrap()).unwrap();
    let imported=s.exercise("Import",json!({"Import":{"Portable":packaged}}),
        "/Import/Portable",json!("{}"),"damaged portable model").await;
    assert_eq!(imported["result"]["Policy"]["model"],json!(src));
    let verified=s.exercise("Verify",json!({"Verify":src}),"/Verify/version",
        json!(65535),"unrecognized policy version").await;
    assert_eq!(verified["artifact"],imported["artifact"]);
    assert_eq!(verified["result"]["Policy"]["requirements"],
               json!(src.prepare().unwrap().requirements()));
    assert!(imported["result"]["Policy"].get("requirements").is_none());
    let rule=s.exercise("rule",json!({"rule":"0.5*x0","inputs":1,"outputs":1}),
        "/rule",json!("x1"),"reading outside the declared input width").await;
    let id=&rule["artifact"];
    assert_eq!(*id,verified["artifact"]);
    assert_eq!(id.as_str().unwrap().len(),64);
    let exported=s.exercise("export",json!({"export":id}),"/export",
        json!("../foreign"),"invalid artifact key").await;
    assert_eq!(exported,serde_json::from_str::<Value>(&packaged).unwrap());
    let reopened=Model::open(&serde_json::to_vec(&exported).unwrap()).unwrap();
    assert_eq!(json!(reopened),json!(src));
    let repo=s.exercise("library",json!({"library":{"artifact":id}}),"/library/artifact",
        json!("../foreign"),"invalid library key").await;
    assert_eq!(repo["policies"][0]["artifact"],*id);
    assert_eq!(repo["policies"][0]["present"],true);
    let output=s.exercise("Infer",json!({"Infer":{"model":src,"input":[0.5],"state":[]}}),
        "/Infer/input",json!([]),"missing input").await;
    assert_eq!(output["result"]["Inference"]["output"],json!([0.25]));
    let runtime=json!({"model":{"artifact":id,"inputs":[{"read":"/event/x"}],"outputs":["y"]}});
    let resident=s.exercise("infer_artifact",json!({"infer_artifact":runtime,
        "input":[0.5],"state":[],"budget_ms":30000}),"/input",json!([0.5,0.5]),
        "too many input coordinates").await;
    assert_eq!(resident,json!([[0.25],[]]));
    send(s.engine,json!({"do":"model","task":{"infer_artifact":runtime,"retire":true}})).await.unwrap();

    let p=hinge();
    let deployment=p.deployment().unwrap();
    let snapshot=p.snapshot().unwrap();
    let profile=s.exercise("Profile",json!({"Profile":[deployment,snapshot]}),
        "/Profile/1/schema/revision",json!(21),"stale owner revision").await;
    assert_eq!(profile["result"]["Profile"]["samples"],128);
    assert_eq!(profile["result"]["Profile"]["period_ns"],p.binding().period_ns);
    let ported=s.exercise("Transfer",json!({"Transfer":{"source":{"Deployment":deployment},
        "target":snapshot,"options":transfer()}}),"/Transfer/options/tick_ns",
        json!(0),"no target clock").await;
    assert_eq!(ported["result"]["Transfer"]["sample_every"],20);
    assert_eq!(ported["result"]["Transfer"]["needs_fresh_activation"],true);
    let graph=format!("sha256:{}",nucleus::json::sha256_hex(&deployment).unwrap());
    let control=s.exercise("Controller",json!({"Controller":{"deployment":deployment,
        "world":p.problem.world,"objective":p.problem.goal,"binding_digest":graph}}),
        "/Controller/binding_digest",json!("unverified"),"invalid binding digest").await;
    assert_eq!(control["result"]["Controller"]["comparison"]["decisions"],8);
    assert_eq!(control["result"]["Controller"]["package"]["deployment"],json!(deployment));
}

async fn lowered(s:&mut Suite<'_>) {
    let p=hinge();
    let artifact=send(s.engine,json!({"do":"model","task":{"Verify":p.model().unwrap()}})).await.unwrap();
    let field=|name:&str,unit:&str,limit:f64|json!({"meaning":name,"unit":unit,
        "delivery":"value","domain":{"number":{"min":-limit,"max":limit,"unit":unit}}});
    let mut graph=json!(nucleus::geist::graph::Graph::direct());
    graph["nodes"]["policy"]=json!({"version":1,
        "processor":{"kind":"model","artifact":artifact["artifact"],
            "inputs":["angle","rate"],"outputs":["force"]},
        "inputs":{"angle":{"field":field("angle","rad",1e6),
            "source":{"from":"event","path":"/observations/angle"}},
            "rate":{"field":field("rate","rad/s",1e6),
            "source":{"from":"event","path":"/observations/rate"}}},
        "outputs":{"force":field("torque","N·m",0.25)}});
    graph["exports"]["force"]=json!({"node":"policy","port":"force"});
    let spec=json!({"schema":p.snapshot().unwrap().schema,"world":p.problem.world,
        "node":"policy","outputs":{"torque":"force"},"objective":p.problem.goal,
        "period_ns":20000000,"hold_ns":20000000,
        "draft":{"name":"Brake","runtime":{"graph":graph},"result":{"read":"/model/force"},
            "budget_ms":3000,"reads":{}}});
    let lowered=s.exercise("controller",json!({"controller":spec}),"/controller/schema/revision",
        json!(99),"replaced feature generation").await;
    assert_eq!(lowered["enabled"],false);
    assert_eq!(lowered["authority"],"preview");
    assert_eq!(lowered["artifact"],artifact["artifact"]);
    assert_eq!(lowered["controller"]["actions"][0]["max"],0.25);
    assert_eq!(lowered["comparison"]["decisions"],8);
}

async fn simulation(s:&mut Suite<'_>) {
    let p=hinge();
    let problem=&p.problem;
    let model=p.model().unwrap();
    let wrong=Model::rule("x0",1,1).unwrap();
    let evaluation=s.exercise("Compare",json!({"Compare":[problem,model]}),
        "/Compare/1",json!(wrong),"policy does not match the feature inputs").await;
    assert_eq!(evaluation["result"]["Comparison"]["decisions"],8);
    assert_eq!(evaluation["result"]["Comparison"]["predicted"],false);
    let other=Model::rule("0.1",2,1).unwrap();
    let paired=s.exercise("ComparePair",json!({"ComparePair":{"data":{"Simulation":problem},
        "config":config(),"left":model,"right":other}}),"/ComparePair/right",
        json!(wrong),"models with different input widths").await;
    assert_eq!(paired["result"]["Pair"]["first_action"]["at_ns"],0);
    let capture=json!({"problem":problem,"teacher":model,"episodes":8,"seed":11});
    let mut observations=Value::Null;
    let mut transfers=Value::Null;
    for (op,result) in [("Measure","Measurements"),("Record","Rows"),("Transitions","Rows")] {
        let issued=s.exercise(op,json!({(op):capture}),&format!("/{op}/episodes"),
            json!(0),"empty recording").await;
        let output=&issued["result"][result];
        let rows=if op=="Measure" {&output["rows"]} else {output};
        assert_eq!(rows.as_array().unwrap().len(),64,"{op}");
        assert_eq!(rows[0]["episode"],11);
        match op {
            "Measure" => observations=output.clone(),
            "Transitions" => transfers=output.clone(),
            _ => {
                assert_eq!(rows[0]["input"].as_array().unwrap().len(),2);
                assert_eq!(rows[0]["target"].as_array().unwrap().len(),1);
            }
        }
    }
    let actual=&observations["rows"][0];
    assert_eq!(transfers[0]["target"],actual["after"]);
    assert_eq!(transfers[0]["input"][4],actual["applied"][0]);
    let settings=json!({"choices":[[0.],[-0.5],[0.5]],"episodes":3,"segment":4});
    let policy=s.exercise("Ppo",json!({"Ppo":{"problem":problem,"settings":settings,
        "config":config(),"resume":null}}),"/Ppo/settings/choices",json!([[0.]]),
        "no alternative action").await;
    assert_eq!(policy["result"]["Ppo"]["complete"],true);
    assert_eq!(policy["result"]["Ppo"]["first_trajectory"].as_array().unwrap().len(),8);
    let encoder=Model::rule("x0,x1",4,2).unwrap();
    let latent=s.exercise("Latent",json!({"Latent":{"encoder":encoder,
        "config":config(),"rows":transfers,"resume":null}}),"/Latent/encoder",
        json!(wrong),"incompatible frozen encoder").await;
    let readout=&latent["result"]["Latent"];
    assert_eq!(readout["complete"],true);
    assert!(readout["readout_test"].is_number());
    let forecast=s.exercise("Forecast",json!({"Forecast":{"data":observations,"config":config(),
        "model":readout["model"],"horizon":2,"event":null,"plan":null}}),
        "/Forecast/horizon",json!(0),"empty prediction horizon").await;
    let prediction=&forecast["result"]["Forecast"];
    assert_eq!(prediction["invariant_inputs"],json!([2,3]));
    let horizons=prediction["horizons"].as_array().unwrap();
    assert_eq!(horizons.len(),2);
    for horizon in horizons {
        assert!(horizon["test"]["samples"].as_u64().unwrap()>0);
        // The latent encoder is already four layers deep. Neither the target
        // nor wind may drift while it predicts the two moving coordinates.
        for i in [2,3] {
            assert_eq!(horizon["test"]["rmse"][i].as_f64(),Some(0.));
        }
    }
}

async fn verify_plan(s:&mut Suite<'_>) {
    let mut problem=hinge().problem;
    problem.goal.horizon=2;
    problem.binding.actions[0].min=-0.25;
    let snap=problem.validate().unwrap();
    let candidates=[0.,-0.5,-0.25].map(|v|{
        let step=json!({"action":[v],"events":[],"duration_ns":problem.binding.period_ns});
        json!({"label":format!("level {v}"),"steps":[step,step]})
    });
    let plan=json!({"generation":snap.schema.digest().unwrap(),
        "start_id":Reference::start_id(&problem).unwrap(),"start":snap.values,"memory":[],
        "goals":[{"port":0,"target":0.,"min":-1.,"max":1.,"weight":1.,
            "terminal_weight":1.,"max_error":0.05}],"effort":0.,"minimum_validation_episodes":1,
        "candidates":candidates});
    let reply=s.exercise("VerifyPlan",json!({"VerifyPlan":{"problem":problem,"plan":plan,
        "ranking":null,"trials":3}}),"/VerifyPlan/plan/start/0",json!(0.7),
        "forecast begins at a different state").await;
    let result=&reply["result"]["VerifiedPlan"];
    assert_eq!(result["exhaustive"],true);
    assert!(result["scores"][1]["declined"].is_string());
    assert_eq!(result["selected"],2);
}

async fn training(s:&mut Suite<'_>) {
    let p=hinge();
    let rows:Vec<_>=(0..8).map(|i|json!({"episode":i,"input":[i as f64/8.,0.],"target":[]})).collect();
    let labelled=s.exercise("Label",json!({"Label":{"teacher":p.model().unwrap(),
        "rows":rows,"config":config()}}),"/Label/rows",json!([]),"no observations").await;
    let examples=&labelled["result"]["Rows"];
    assert_eq!(examples[4]["target"][0],-0.125);
    let fitted=s.exercise("Fit",json!({"Fit":{"data":{"Examples":examples},"config":config(),
        "initial":null,"resume":null,"epochs":1}}),"/Fit/config/epochs",json!(0),
        "zero training budget").await;
    let fit=&fitted["result"]["Training"];
    assert_eq!(fit["complete"],true);
    assert!(fit["test"].is_number());
    let evaluation=s.exercise("Evaluate",json!({"Evaluate":{"model":fit["model"],
        "rows":examples,"config":config()}}),"/Evaluate/rows",json!([]),
        "missing evaluation dataset").await;
    assert_eq!(evaluation["result"]["Assessment"]["test"]["rows"],1);
    let settling=s.exercise("Settling",json!({"Settling":{"seed":7,"epochs":1,"resume":null}}),
        "/Settling/seed",json!(0),"unsupported seed").await;
    let cp=&settling["result"]["Settling"]["checkpoint"];
    let tested=s.exercise("EvaluateSettling",json!({"EvaluateSettling":{"checkpoint":cp}}),
        "/EvaluateSettling/checkpoint/seed",json!(17),"checkpoint identity changed").await;
    let report=&tested["result"]["SettlingAssessment"];
    assert_eq!(report["acceptance"].as_array().unwrap().len(),4);
    assert_eq!(report["stress"].as_array().unwrap().len(),2);
    for pair in report["acceptance"].as_array().unwrap() {
        assert_eq!(pair["trained"]["path_digest"],pair["reloaded"]["path_digest"]);
    }

    let mut project=p.clone();
    project.set_rows(serde_json::from_value(examples.clone()).unwrap()).unwrap();
    let draft=send(s.engine,json!({"do":"train","operation":{"Create":{"project":project,
        "method":"Demonstrations","lifetime":"View"}}})).await.unwrap();
    let id=&draft["id"];
    let status=send(s.engine,json!({"do":"train","operation":{"Start":{"id":id}}})).await.unwrap();
    assert_eq!(status["status"],"Completed");
    let saved=s.exercise("job",json!({"job":id}),"/job",json!("../missing"),
        "invalid training job identifier").await;
    assert_eq!(saved["artifact"],fitted["artifact"]);
    let ported=s.exercise("transfer_job",json!({"transfer_job":{"id":id,
        "target":p.snapshot().unwrap(),"options":transfer()}}),"/transfer_job/options/tick_ns",
        json!(3_000_000),"target clock does not divide the interval").await;
    assert_eq!(ported["result"]["Transfer"]["sample_every"],20);
    assert_eq!(ported["result"]["Transfer"]["needs_fresh_activation"],true);
}

async fn studies(s:&mut Suite<'_>) {
    let r=campaign::Request::example().unwrap();
    let admission=s.exercise("AdmitCampaign",json!({"AdmitCampaign":r}),
        "/AdmitCampaign/version",json!(0),"unsupported experiment version").await;
    let estimated=&admission["result"]["ExperimentCost"];
    assert!(estimated["steps"].as_u64().unwrap()>0);
    let executed=s.exercise("Campaign",json!({"Campaign":r}),"/Campaign/withheld",
        json!(0),"no independent trials").await;
    let result=&executed["result"]["Campaign"];
    assert_eq!(result["reservation"],*estimated);
    assert_eq!(result["validation"].as_object().unwrap().len(),2);
    let law=s.exercise("OfflineRule",json!({"OfflineRule":{"Hinge":{"tolerance_nm":0.005}}}),
        "/OfflineRule/Hinge/tolerance_nm",json!(-1.),"negative comparison tolerance").await;
    assert!(!law["result"]["OfflineRule"]["evidence"]["attempts"].as_array().unwrap().is_empty());

    let task=[7u8;32];
    let candidates=[1u8,2u8].map(|i|json!({"policy":vec![i;32],"clip":vec![i+3;32],
        "start_and_disturbances":vec![6u8;32],"duration_ns":200000000,
        "score":{"task":task,"checks":[{"name":"valid","source":"replay","unit":"count",
            "worst":0.,"at_ns":0,"verdict":"Pass"}],"objectives":[0.,0.,0.,0.,0.]}}));
    let views=json!({"task":task,"rubric":vec![9u8;32],"seed":5,"budget":2,"cost_micros":0,
        "candidates":candidates,"votes":[],"next":{"first":0,"second":1,"evaluation_only":false}});
    let request=s.exercise("Preferences",json!({"Preferences":views}),
        "/Preferences/next/second",json!(0),"same clip on both sides").await;
    let next=&request["result"]["Preferences"]["next"];
    assert_eq!(next["clips"].as_array().unwrap().len(),2);
    assert_ne!(next["clips"][0],next["clips"][1]);
    let spec=json!({"method":lince_laboratory::avr_gpio::METHOD,"trust_local":true,
        "input":lince_laboratory::avr_gpio::PROGRAM,"parameters":""});
    let answer=s.exercise("study",json!({"study":spec}),"/study/input",json!("bad opcode"),
        "invalid study source").await;
    let page=s.exercise("study_output",json!({"study_output":answer["output"],"limit":4096}),
        "/limit",json!(0),"zero page length").await;
    assert_eq!(page["next"],answer["bytes"]);
    assert!(page["text"].as_str().unwrap().contains("BREAK at cycle 8"));
    let mut draft=Subject::Clock.draft();
    draft.budget.trials=0;
    let capture=s.exercise("subject",json!({"subject":Subject::Clock,"draft":Subject::Clock.draft()}),
        "/draft",json!(draft),"no reserved trials").await;
    assert_eq!(capture["experiment"].as_str().unwrap().len(),64);
    assert!(capture["capture"].is_object());
}

pub(super) async fn exercise(out:&mut Receipts) {
    let (engine,_home)=host().await;
    let mut suite=Suite {engine:&engine,out};
    let mut failures=Vec::new();
    isolate(&mut failures,"model artifacts",artifacts(&mut suite)).await;
    isolate(&mut failures,"model graph",lowered(&mut suite)).await;
    isolate(&mut failures,"model simulation",simulation(&mut suite)).await;
    isolate(&mut failures,"model verification",verify_plan(&mut suite)).await;
    isolate(&mut failures,"model training",training(&mut suite)).await;
    isolate(&mut failures,"model studies",studies(&mut suite)).await;
    assert!(failures.is_empty(),"Model failures {failures:?}");
}
