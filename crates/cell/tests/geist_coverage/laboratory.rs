//! Drive the same private Cell, queue and worker registry as an interactive
//! laboratory session. Each proof needs a rejected request and an observable
//! result. Training proofs additionally need a committed checkpoint.
use super::*;
use management::Receipts;
#[path="laboratory/studies.rs"]
mod studies;
use lince_laboratory::geist::control::{
    Channel, Schema, forecast::{Capture, journal::Journal},
    jobs::{Lifetime, Method, Operation, Queue, starter}, model::Model,
    project::{Package, Project}, store::Snapshot, train::{Config, Example},
    trial::World,
};

fn record(out: &mut Receipts, family: &str, member: &str, value: &Value, refusal: &str) {
    assert!(!value.is_null(), "{family}/{member}");
    let detail = json!({
        "kind":"private Laboratory owner",
        "refusal":refusal,
        "digest":nucleus::json::sha256_hex(value).unwrap(),
    });
    out.entry(format!("{family}/{member}")).or_insert(detail);
}

// Run through a real binding as well as the top-level operator requests. The
// binding checks independently reject a foreign version before installation.
async fn action(engine: &Engine, member: &str, args: Value) -> Value {
    let mut draft = json!({"name":format!("Laboratory {member}"),"runtime":"rule","reads":{},
        "budget_ms":60000,"actions":[{"call":{"owner":"laboratory",
        "version":2,"member":member,"args":args},"slots":{}}]});
    assert!(send(engine,json!({"do":"install","draft":draft})).await.is_err());
    draft["actions"][0]["call"]["version"] = json!(1);
    let key = send(engine,json!({"do":"install","draft":draft})).await.unwrap();
    let id = &key["binding"];
    send(engine,json!({"do":"change","binding":id,"change":"enable"})).await.unwrap();
    let trial = send(engine,json!({"do":"invoke","binding":id,"ticket":"test","review":true}))
        .await.unwrap();
    assert_eq!(trial["status"], "proposed", "{trial}");
    let receipt = send(engine,json!({"do":"review","binding":id,"ticket":"test","accept":true}))
        .await.unwrap();
    assert_eq!(receipt["status"], "committed", "{receipt}");
    receipt["effects"][0].clone()
}

fn config() -> Config {
    Config { hidden: vec![3], epochs: 1, batch: 4, population: 4, episodes: 2, ..Config::default() }
}

fn readings() -> (Snapshot, Vec<Example>) {
    let snapshot = Snapshot {
        schema: Schema {
            identity: "Calibration bench".into(), revision: 7,
            inputs: vec![Channel::real("reading","m",-10.,10.)],
            outputs: vec![Channel::real("setpoint","m",-10.,10.)],
        },
        values: vec![Some(0.25)],
    };
    let rows = (0..8).map(|episode| Example {
        episode, input: vec![episode as f64 / 10.], target: vec![0.25],
    }).collect();
    (snapshot, rows)
}

struct Training<'a> {
    engine: &'a Engine,
    out: &'a mut Receipts,
}

impl Training<'_> {
    async fn submit(&mut self, operation: Value, provider: Option<&str>) -> Value {
        let (name, mut rejected) = if let Some(name) = operation.as_str() {
            (name, json!({"do":"train","operation":operation,"provider":"unattached"}))
        } else {
            let name = operation.as_object().unwrap().keys().next().unwrap().as_str();
            (name, json!({"do":"train","operation":operation}))
        };
        let refusal = match name {
            "List" | "DescribeProvider" => "unattached provider",
            "Create" => {
                rejected["operation"][name]["project"]["config"]["epochs"] = json!(0);
                "zero training epochs"
            }
            "Prepare" => {
                rejected["operation"][name]["period_ns"] = json!(0);
                "zero sampling period"
            }
            "CreateForecast" => {
                rejected["operation"][name]["data"]["rows"][0]["duration_ns"] = json!(0);
                "zero observation interval"
            }
            "CreateForecastLog" => {
                rejected["operation"][name]["journal"]["max_segments"] = json!(0);
                "zero waveform segment limit"
            }
            "CaptureForecast" => {
                rejected["operation"][name]["capture"]["episodes"] = json!(65537);
                "capture beyond the transition budget"
            }
            _ => {
                rejected["operation"][name]["id"] = json!("../foreign");
                "invalid private job identifier"
            }
        };
        let invalid: Request = serde_json::from_value(rejected).unwrap();
        assert!(self.engine.geist(None,invalid).await.is_err(), "{name} accepted {refusal}");
        let response = send(self.engine,json!({"do":"train","operation":operation,"provider":provider}))
            .await.unwrap_or_else(|why|panic!("Laboratory {name}: {why}"));
        record(self.out,"jobs",name,&response,refusal);
        response
    }

    async fn job(&mut self, name: &str, id: &Value) -> Value {
        self.submit(json!({(name):{"id":id}}),None).await
    }

    async fn finish(&mut self, draft: &Value, provider: Option<&str>, resume: bool) -> Value {
        let method = draft["method"].as_str().unwrap();
        let id = &draft["id"];
        let action = if resume { "Resume" } else { "Start" };
        if provider.is_some() {
            let unapproved = json!({"do":"train","operation":{(action):{"id":id}}});
            assert!(send(self.engine,unapproved).await.is_err());
        }
        let started = self.submit(json!({(action):{"id":id}}),provider).await;
        assert_eq!(started["epoch"],1,"{method} {started}");
        let complete = self.job("Wait",id).await;
        assert_eq!(complete["id"],*id);
        assert_eq!(complete["method"],method);
        assert_eq!(complete["status"],"Completed","{method} {complete}");
        assert_eq!(complete["epoch"],draft["epochs"]);
        assert!(!complete["checkpoint"].is_null());
        record(self.out,"methods",method,&complete,match method {
            "Provider" | "External" => "starting the external job without its provider",
            "Settling" => "seed outside the approved settling set",
            "Latent" => "transition with no elapsed time",
            _ => "project with zero training epochs",
        });
        complete
    }

    async fn fit(&mut self, project: &Value, method: Value, provider: Option<&str>) -> Value {
        let draft = self.submit(json!({"Create":{
            "project":project,"method":method,"lifetime":"View"}}),provider).await;
        assert_eq!(draft["status"],"Draft");
        self.finish(&draft,provider,false).await
    }
}

// The Cell automatically continues a started job. Use the public queue in a
// separate scratch directory for the manual Step route to avoid racing it.
fn manual_step(out: &mut Receipts) {
    use lince_worker::{Cancel,Launcher};
    let root = tempfile::tempdir().unwrap();
    let launcher = Launcher::this_program(root.path().to_path_buf()).unwrap();
    let queue = Queue::open(&root.path().join("jobs")).unwrap();
    let cancel = Cancel::new().unwrap();
    let call = |op| queue.execute(op,&launcher,&cancel,None);
    let (snapshot,rows) = readings();
    let mut project = starter(snapshot,1_000_000,rows).unwrap();
    project.assign(Config {epochs:2,..config()}).unwrap();
    let draft = call(Operation::Create {project:Box::new(project),
        method:Method::Demonstrations,lifetime:Lifetime::View}).unwrap();
    let id = draft["id"].as_str().unwrap().to_owned();
    assert!(call(Operation::Step {id:id.clone()}).is_err());
    let first = call(Operation::Start {id:id.clone()}).unwrap();
    assert_eq!(first["status"],"Running");
    assert_eq!(first["epoch"],1);
    let next = call(Operation::Step {id}).unwrap();
    assert_eq!(next["status"],"Completed");
    assert_eq!(next["epoch"],2);
    assert_ne!(first["checkpoint"],next["checkpoint"]);
    record(out,"jobs","Step",&next,"manual epoch on a draft");
}

async fn prepare(t: &mut Training<'_>) -> Value {
    let (snapshot,rows) = readings();
    let project = t.submit(json!({"Prepare":{
        "snapshot":snapshot,"period_ns":1_000_000,"config":config(),"rows":rows}}),None).await;
    assert_eq!(project["rows"],json!(rows));
    project
}

async fn lifecycle(t: &mut Training<'_>, project: &Value) {
    let draft = t.submit(json!({"Create":{
        "project":project,"method":"Demonstrations","lifetime":"View"}}),None).await;
    assert_eq!(draft["status"], "Draft");
    let estimate = t.job("Estimate",&draft["id"]).await;
    assert!(estimate["block_cost"].as_u64().unwrap() > 0);
    assert_eq!(estimate["completed"],0);
    let candidate = t.finish(&draft,None,false).await;
    let id = &candidate["id"];
    let estimate = t.job("Estimate",id).await;
    assert_eq!(estimate["block_cost"],0);
    assert_eq!(estimate["completed"],1);
    let inspect = t.job("Inspect",id).await;
    let mut read = json!({"do":"read","call":{"owner":"laboratory","subject":id,
        "member":"inspect","version":1}});
    let events = send(t.engine,read.clone()).await.unwrap();
    assert_eq!(events["events"],inspect["events"]);
    assert_eq!(events["cursor"],candidate["cursor"]);
    read["call"]["subject"]=json!("../foreign");
    assert!(send(t.engine,read).await.is_err());
    record(t.out,"laboratory-members","inspect",&events,"invalid private job identifier");
    let branch = t.job("Fork",id).await;
    assert_ne!(branch["id"],*id);
    let fork = &branch["id"];
    assert_eq!(t.job("Enqueue",fork).await["status"],"Queued");
    assert_eq!(t.job("Pause",fork).await["status"],"Paused");
    let finished = t.finish(&branch,None,true).await;
    let evaluation = t.job("Evaluate",id).await;
    assert!(evaluation["training"]["rows"].as_u64().unwrap()>0);
    assert!(evaluation["test"]["loss"].is_number());
    let paired = t.submit(json!({"Compare":{"id":id,"other":fork}}),None).await;
    assert_eq!(paired["left"],evaluation);
    assert_eq!(paired["right"],evaluation);
    assert!(paired["difference"].is_object());
    assert_eq!(finished["epoch"],candidate["epoch"]);
    let export = t.job("Export",id).await;
    Package::open(&serde_json::to_vec(&export).unwrap()).unwrap();
    let offer = t.job("Offer",id).await;
    assert_eq!(offer["deployment"],export["deployment"]);
    let cancelled = t.job("Fork",id).await;
    let retired = &cancelled["id"];
    assert_eq!(t.job("Enqueue",retired).await["status"],"Queued");
    assert_eq!(t.job("Close",retired).await["status"],"Paused");
    assert_eq!(t.job("Cancel",retired).await["status"],"Cancelled");
    assert_eq!(t.job("Delete",retired).await["deleted"],true);
    let list = t.submit(json!("List"),None).await;
    let rows = list.as_array().unwrap();
    assert!(rows.iter().any(|r|r["id"]==*id));
    assert!(rows.iter().all(|r|r["id"]!=*retired));
}

async fn learning(t: &mut Training<'_>, project: &Value) {
    let fit = t.fit(project,json!("Rule"),None).await;
    assert_eq!(fit["method"],"Rule");
    t.fit(project,json!({"Sequence":{"frames":3}}),None).await;
    let mut tune:Project = serde_json::from_value(project.clone()).unwrap();
    let model = Model::dense(vec![1,1],vec![vec![0.1]],vec![vec![0.]]).unwrap();
    tune.install(model,"Fresh readout".into()).unwrap();
    t.fit(&json!(tune),json!("FineTune"),None).await;

    let mut pendulum = Project::new(World::default()).unwrap();
    pendulum.problem.goal.horizon=8;
    pendulum.assign(config()).unwrap();
    t.fit(&json!(pendulum),json!("Reward"),None).await;
    t.fit(&json!(pendulum),json!({"Ppo":{"choices":[[0.],[-0.5],[0.5]],
        "episodes":3,"segment":4}}),None).await;
    let invalid = json!({"do":"train","operation":{"CreateSettling":{
        "seed":8,"epochs":1,"lifetime":"View"}}});
    assert!(send(t.engine,invalid).await.is_err());
    let draft = action(t.engine,"train",json!({"CreateSettling":{
        "seed":7,"epochs":1,"lifetime":"View"}})).await;
    assert_eq!(draft["method"],"Settling");
    assert_eq!(draft["status"],"Draft");
    record(t.out,"jobs","CreateSettling",&draft,"seed outside the approved settling set");
    record(t.out,"laboratory-members","train",&draft,"unsupported binding member version");
    t.finish(&draft,None,false).await;

    let capture = Capture {problem:pendulum.problem.clone(),teacher:None,episodes:8,seed:13};
    let data = capture.clone().run(||false).unwrap();
    assert_eq!(data.rows.len(),64);
    let journal = Journal::from_capture(data.clone()).unwrap();
    // The forecast learns the complete owner state, including target and wind.
    // Encode just its moving coordinates to avoid constant latent dimensions.
    let encoder = Model::rule("x0,x1",data.schema.inputs.len(),2).unwrap();
    let latent = t.submit(json!({"CreateForecast":{"data":data,"config":config(),
        "method":{"Latent":{"encoder":encoder}},"lifetime":"View"}}),None).await;
    t.finish(&latent,None,false).await;
    let log = t.submit(json!({"CreateForecastLog":{"journal":journal,"config":config(),
        "method":"Demonstrations","lifetime":"View"}}),None).await;
    assert_eq!(log["status"],"Draft");
    let measured = t.submit(json!({"CaptureForecast":{"capture":capture,"config":config(),
        "method":"Demonstrations","lifetime":"View"}}),None).await;
    assert_eq!(measured["observations"],log["observations"]);
    assert!(!log["observations"].is_null());
    let predictor = t.finish(&measured,None,false).await;
    let report = t.submit(json!({"Forecast":{"id":predictor["id"],"horizon":3}}),None).await;
    assert_eq!(report["horizons"].as_array().unwrap().len(),3);
    assert!(report["horizons"][2]["test"]["samples"].as_u64().unwrap()>0);
    let learned = t.submit(json!({"TrainInForecast":{"id":predictor["id"],
        "project":pendulum,"method":"Reward","lifetime":"View"}}),None).await;
    assert_eq!(learned["status"],"Draft");
    assert_eq!(learned["parent"][0],predictor["id"]);
}

#[cfg(unix)]
async fn provider(t: &mut Training<'_>, project: &Value) {
    // The shipping loopback example has no network provider or credentials.
    // Always reap our child, including on an assertion failure.
    struct Service(std::process::Child);
    impl Drop for Service {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("fixture.sock");
    let mut server = Service(std::process::Command::new("python3").arg("-IB")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"),"/../laboratory/examples/geist_service.py"))
        .arg(&socket).spawn().unwrap());
    tokio::time::timeout(std::time::Duration::from_secs(10),async {
        while !socket.exists() {
            assert!(server.0.try_wait().unwrap().is_none());
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    send(t.engine,json!({"do":"provider","name":"example","socket":socket})).await.unwrap();
    let spec = t.submit(json!("DescribeProvider"),Some("example")).await;
    assert!(spec.is_object());
    t.fit(project,json!({"Provider":spec}),Some("example")).await;
    t.fit(project,json!("External"),Some("example")).await;
    let retired = send(t.engine,json!({"do":"provider","name":"example","socket":null})).await.unwrap();
    assert_eq!(retired["attached"],false);
}

async fn members(engine: &Engine, out: &mut Receipts) {
    let example = json!({"do":"read","call":{"owner":"laboratory","subject":"field",
        "member":"site","version":1,"args":{"do":"example"}}});
    let mut missing = example.clone();
    missing["call"]["subject"]=json!("");
    assert!(send(engine,missing).await.is_err());
    let site = send(engine,example).await.unwrap();
    assert_eq!(site,json!(lince_laboratory::geist::site::project::Request::example()));
    record(out,"laboratory-members","site",&site,"missing scenario branch");
    let model = action(engine,"model",json!({"rule":"x0 * 0.5","inputs":1,"outputs":1})).await;
    assert_eq!(model["artifact"].as_str().unwrap().len(),64);
    assert!(model["result"]["Policy"]["model"].is_object());
    record(out,"laboratory-members","model",&model,"unsupported binding member version");

    let method = lince_laboratory::thermistor::METHOD;
    let spec = json!({"method":method,"trust_local":true,
        "input":"B44 teaching load in the one-node stage 148 thermal ladder",
        "parameters":{"json":["5","10","0.004","5","128"]}});
    let mut changed = spec.clone();
    changed["parameters"]["json"][1]=json!("0");
    assert!(send(engine,json!({"do":"model","task":{"study":changed}})).await.is_err());
    let answer = action(engine,"study",spec).await;
    assert_eq!(answer["method"],method);
    assert_eq!(answer["output"].as_str().unwrap().len(),64);
    let mut read = json!({"do":"read","call":{"owner":"laboratory","subject":answer["output"],
        "version":1,"member":"output","args":{"limit":0}}});
    assert!(send(engine,read.clone()).await.is_err());
    read["call"]["args"]["limit"]=json!(65536);
    let page = send(engine,read).await.unwrap();
    assert_eq!(page["done"],true);
    assert_eq!(page["next"],answer["bytes"]);
    assert!(page["text"].as_str().unwrap().contains("Solved steady rise"));
    record(out,"laboratory-members","output",&page,"zero page size");
    record(out,"laboratory-members","study",&answer,"unsupported binding member version");
    record(out,"studies","thermistor::METHOD",&answer,"zero resistance");
}

pub(super) async fn exercise(out:&mut Receipts) {
    let (engine,_storage)=host().await;
    let mut failures=Vec::new();
    isolate(&mut failures,"Laboratory members",members(&engine,out)).await;
    isolate(&mut failures,"manual step",async {manual_step(out)}).await;
    isolate(&mut failures,"Laboratory studies",async {studies::exercise(out)}).await;
    let mut training = Training {engine:&engine,out};
    let project = Box::pin(prepare(&mut training)).await;
    isolate(&mut failures,"job lifecycle",lifecycle(&mut training,&project)).await;
    isolate(&mut failures,"learning",learning(&mut training,&project)).await;
    #[cfg(unix)]
    isolate(&mut failures,"provider",provider(&mut training,&project)).await;
    assert!(failures.is_empty(),"Laboratory failures {failures:?}");
}
