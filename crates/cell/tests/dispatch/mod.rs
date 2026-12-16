//! Hold the conversion, output bound and input sequence fixed. Scheduling is
//! synthetic and serial, outside the solver. Slow requests never stall a tick.
use engine::Engine;
use lince_laboratory::geist::control::{
    Binding, Command, Controller, Decision, Feature, Mode, Reply, Response, Router, Schema, model::Model,
};
use serde_json::{Value,json};
use std::{
    fs, path::{Path,PathBuf}, sync::{Arc,Mutex}, time::{Duration,Instant},
};
mod machine;
mod metrics;
use machine::{Axis,Link,Service};
use metrics::{Call,Host,Series,Stats,add,delta,load,ns};

const WORKER:&[u8]=include_bytes!("../../../laboratory/examples/geist_worker.py");
const PERIOD:u64=20_000_000;
const SINGLE:u64=100;
const WARMUP:u64=500;
const CALLS:u64=3_000;
const REPETITIONS:usize=5;
const FIXTURE:[f64;8]=[0.25,-0.25,0.,0.375,-0.125,-0.5,0.5,0.125];
const TOLERANCE:f64=1e-12;

async fn send(engine:&Engine,v:Value)->Result<Value,String>{
    engine.geist(None,serde_json::from_value(v).map_err(|e|e.to_string())?)
        .await.map_err(|e|e.to_string())
}

struct Bench<'a> {
    engine:&'a Engine, root:&'a Path, axis:Arc<Link>, model:Model,
    artifact:String, command:Value, client:Value, service:Service, ticks:u64,
}

impl Bench<'_> {
    fn runtime(&self)->Value {
        json!({"model":{"artifact":self.artifact,"inputs":[],"outputs":["y0"]}})
    }
    async fn prepare(&self)->Value {
        send(self.engine,json!({"do":"model","task":{
            "infer_artifact":self.runtime(),"prepare_only":true,"budget_ms":30000
        }})).await.unwrap()
    }
    async fn retire(&self) {
        let answer=send(self.engine,json!({"do":"model","task":{
            "infer_artifact":self.runtime(),"retire":true
        }})).await.unwrap();
        assert_eq!(answer["retired"],true);
    }
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
enum Route { Command, Client, Service, ModelGraph, CellArtifact, Prepared }

impl Route {
    fn service(self)->bool { matches!(self,Self::Client | Self::Service) }
    fn command(self)->bool { matches!(self,Self::Client | Self::Command) }
    fn cached(self)->bool { matches!(self,Self::ModelGraph | Self::CellArtifact) }
}

enum Active {
    Graph(Value),
    Artifact(Router),
    Local(Controller),
}

impl Active {
    async fn start(b:&Bench<'_>,route:Route)->Self {
        let schema=Axis::default().schema().unwrap();
        let binding=Binding::direct(&schema,PERIOD);
        let processor=match route {
            Route::Command=>b.command.clone(),
            Route::Client=>b.client.clone(),
            Route::Service=>json!({"kind":"provider","revision":b.artifact,
                "name":"calculator","persistent":true,"read_only":true}),
            Route::ModelGraph=>json!({"kind":"model","artifact":b.artifact,
                "inputs":["x0"],"outputs":["y0"]}),
            Route::CellArtifact=>return Self::Artifact(Router::new(
                schema,binding,&*b.axis.0.lock().unwrap(),Mode::Live).unwrap()),
            Route::Prepared=>return Self::Local(Controller::attach(
                &schema,&binding,&b.model,&*b.axis.0.lock().unwrap(),Mode::Live).unwrap()),
        };
        let saved=send(b.engine,json!({"do":"install","draft":machine::draft(processor)})).await.unwrap();
        let id=saved["binding"].clone();
        send(b.engine,json!({"do":"change","change":"enable","binding":id})).await.unwrap();
        Self::Graph(id)
    }

    async fn invoke(&mut self,b:&Bench<'_>,i:u64,x:f64)->Result<Call,String> {
        let begin=Instant::now();
        let now=i*PERIOD;
        b.axis.0.lock().unwrap().input=x;
        let mut row=Call::default();
        match self {
            Self::Graph(id)=>{
                let request=json!({"do":"invoke","binding":id,"event":{"x0":x},
                    "ticket":format!("measure-{i}")});
                row.conversion=ns(begin);
                let reply=send(b.engine,request).await?;
                row.total=ns(begin);
                assert_eq!(reply["status"],"committed","{reply}");
                assert_eq!(reply["usage"]["calls"],1);
                row.node=Some(reply["usage"]["elapsed_us"]["controller"].as_u64().unwrap()*1000);
                row.bytes=reply["usage"]["bytes"].as_u64().unwrap();
            }
            Self::Artifact(router)=>{
                let req=router.request(&mut *b.axis.0.lock().unwrap(),now,[17;32])?
                    .ok_or("No request on the scheduled boundary")?;
                let request=json!({"do":"model","task":{"infer_artifact":b.runtime(),
                    "budget_ms":30000,"state":[],"input":req.input}});
                row.conversion=ns(begin);
                let start=Instant::now();
                let output=send(b.engine,request).await?;
                row.node=Some(ns(start));
                let (values,state):(Vec<f64>,Vec<f64>)=serde_json::from_value(output).unwrap();
                assert!(state.is_empty());
                let reply=Reply{ticket:req.ticket,action:Response::Values(values)};
                // Logical owner time is frozen for each private dispatch. An
                // overrun is counted against the real absolute schedule below.
                let decision=router.reply(&mut *b.axis.0.lock().unwrap(),now,reply)?;
                row.total=ns(begin);
                assert_eq!(decision,Decision::Applied);
            }
            Self::Local(controller)=>{
                let mut owner=b.axis.0.lock().unwrap();
                row.conversion=ns(begin);
                let start=Instant::now();
                let decision=controller.tick(&mut *owner,now)?;
                row.node=Some(ns(start));
                row.total=ns(begin);
                if decision!=Decision::Applied { return Err("Scheduled axis decision was not applied".into()); }
            }
        }
        Ok(row)
    }

    async fn stop(&mut self,b:&Bench<'_>){
        match self {
            Self::Graph(id)=>{
                send(b.engine,json!({"do":"change","change":"release","binding":id})).await.unwrap();
            }
            Self::Artifact(router)=>router.release(&mut *b.axis.0.lock().unwrap()).unwrap(),
            Self::Local(controller)=>controller.release(&mut *b.axis.0.lock().unwrap()).unwrap(),
        }
        let axis=b.axis.0.lock().unwrap();
        assert_eq!(axis.level,None);
        assert!(axis.releases>0);
    }
}

fn observed(b:&Bench<'_>,count:u64,x:f64,k:f64,bias:f64)->bool {
    let axis=b.axis.0.lock().unwrap();
    axis.applications==count && axis.level.is_some_and(|value|
        (value-(x*k+bias)).abs()<=TOLERANCE && value.abs()<=0.5)
}

fn assert_observed(b:&Bench<'_>,count:u64,x:f64,k:f64,bias:f64){
    assert!(observed(b,count,x,k,bias),"Missing, repeated or incorrect command {count}");
}

// Reconcile the actual wire counts at both ends. A forwarded command uses
// pipes and a Unix socket. A direct service has no stdin/stdout hop. Count
// a frame's full assembly only once, separately from transport and model IO.
fn check_transport(route:Route,runner:&Stats,peer:&Stats,n:u64) {
    assert_eq!(peer["calls"],if route.service(){n}else{0});
    assert_eq!(peer["frame_assembly_copy_bytes"],peer["socket_write_bytes"]);
    if route.service() {
        assert!(peer["socket_read_bytes"]>4*n && peer["socket_write_bytes"]>4*n);
    } else {
        assert_eq!(peer["socket_read_bytes"]+peer["socket_write_bytes"],0);
    }
    if route.command() {
        assert_eq!(runner["process_launches"],n);
        assert!(runner["stdin_bytes"]>0 && runner["stdout_bytes"]>0);
        assert!(runner["worker_peak_rss_bytes"]>0);
        assert_eq!(runner["frame_assembly_copy_bytes"],runner["socket_write_bytes"]);
        assert_eq!(runner["socket_write_bytes"],peer["socket_read_bytes"]);
        assert_eq!(runner["socket_read_bytes"],peer["socket_write_bytes"]);
    } else {
        assert!(runner.is_empty());
    }
}

// Each route sees a cold activation, a valid sequence and a valid reading
// whose result exceeds the actuator grant. Refusal must not write even once.
async fn equivalence(b:&Bench<'_>,route:Route,k:f64,bias:f64) {
    *b.axis.0.lock().unwrap()=Axis::default();
    let before=b.service.stats();
    let mut active=Active::start(b,route).await;
    let mut runners=Stats::new();
    let mut peak=0;
    for (i,x) in FIXTURE.into_iter().enumerate(){
        active.invoke(b,i as u64,x).await.unwrap();
        assert_observed(b,i as u64+1,x,k,bias);
        if route.command() {
            let counters=load(&b.root.join("invocation.stats"));
            peak=peak.max(counters["worker_peak_rss_bytes"]);
            add(&mut runners,counters);
        }
    }
    let n=FIXTURE.len() as u64;
    if route.command() { assert_eq!(runners["worker_peak_rss_bytes"],peak); }
    let peer=b.service.after(before["calls"]+if route.service(){n}else{0});
    check_transport(route,&runners,&delta(peer,before.clone()),n);
    assert!(active.invoke(b,n,0.875).await.is_err());
    assert_eq!(b.axis.0.lock().unwrap().applications,n);
    active.stop(b).await;
    assert!(active.invoke(b,n+1,0.).await.is_err());
    assert_eq!(b.axis.0.lock().unwrap().applications,n);
    if route.cached() {
        assert_eq!(b.prepare().await["cache_hit"],true);
        b.retire().await;
    }
    if route.service() {
        let end=b.service.after(before["calls"]+n+1);
        assert_eq!(end["model_loads"],before["model_loads"]);
        let expected=if route==Route::Service{1}else{n+1};
        assert_eq!(end["connections"]-before["connections"],expected);
    }
}

async fn measure(b:&Bench<'_>,route:Route,k:f64,bias:f64,rep:usize)->Value {
    *b.axis.0.lock().unwrap()=Axis::default();
    let process=std::process::id();
    let before_host=Host::read(process);
    let before_peer=b.service.host();
    let start_counts=metrics::snapshot();
    let start_service=b.service.stats();
    let activation=Instant::now();
    let mut active=Active::start(b,route).await;
    let activation_ns=ns(activation);
    let cold=active.invoke(b,0,FIXTURE[0]).await.unwrap();
    assert_observed(b,1,FIXTURE[0],k,bias);
    let cold_counts=metrics::since(start_counts);
    let mut cold_stats=Stats::new();
    let stats_file=b.root.join("invocation.stats");
    if route.command(){cold_stats=load(&stats_file);}
    let cold_server=b.service.after(start_service["calls"]+u64::from(route.service()));
    let initial_before_singles=metrics::snapshot();
    let mut singles=Series::with_capacity(SINGLE);
    let mut runners=Stats::new();
    for i in 0..SINGLE {
        let x=FIXTURE[i as usize % FIXTURE.len()];
        let row=active.invoke(b,1+i,x).await.unwrap();
        singles.push(row,0);
        assert_observed(b,i+2,x,k,bias);
        if route.command(){add(&mut runners,load(&stats_file));}
    }
    let single_cell=metrics::since(initial_before_singles);
    let after_singles=b.service.after(cold_server["calls"]+if route.service(){SINGLE}else{0});
    let single_server=delta(after_singles,cold_server.clone());
    let warming=Instant::now();
    for i in 0..WARMUP {
        let wake=warming+Duration::from_nanos(i*PERIOD);
        std::thread::sleep(wake.saturating_duration_since(Instant::now()));
        let x=FIXTURE[i as usize % FIXTURE.len()];
        active.invoke(b,1+SINGLE+i,x).await.unwrap();
        assert_observed(b,2+SINGLE+i,x,k,bias);
    }
    let warmup_ns=ns(warming);
    let service=if route.service(){
        b.service.after(start_service["calls"]+1+SINGLE+WARMUP)
    }else{b.service.stats()};
    let host=Host::read(process);
    let peer=b.service.host();
    let mut rows=Series::with_capacity(CALLS);
    let mut provider=Stats::new();
    let initial=metrics::snapshot();
    let owner_initial=b.axis.0.lock().unwrap().counters();
    let start=Instant::now();
    for i in 0..CALLS {
        let scheduled=start+Duration::from_nanos(i*PERIOD);
        std::thread::sleep(scheduled.saturating_duration_since(Instant::now()));
        let x=FIXTURE[i as usize % FIXTURE.len()];
        let call=match active.invoke(b,1+SINGLE+WARMUP+i,x).await {
            Ok(call)=>call,
            Err(_) if route==Route::Prepared=>break,
            Err(e)=>panic!("Dispatch failed at {i}: {e}"),
        };
        // Account for the entire interval from absolute due time to
        // completion, including any interruption before invoke started.
        let late=ns(scheduled).saturating_sub(call.total);
        if !observed(b,2+SINGLE+WARMUP+i,x,k,bias) {
            // Retain the incomplete series for the post-write verdict.
            if route==Route::Prepared { break; }
            panic!("Missing, repeated or incorrect command at {i}");
        }
        rows.push(call,late);
        if route.command(){ add(&mut provider,load(&stats_file)); }
    }
    let elapsed=ns(start);
    let cell=metrics::since(initial);
    let owner=b.axis.0.lock().unwrap().counters();
    let owner_delta:Stats=delta(serde_json::from_value(owner).unwrap(),
        serde_json::from_value(owner_initial).unwrap());
    if route!=Route::Prepared { assert_eq!(owner_delta["owner_applications"],CALLS); }
    if route.command() {
        assert_eq!(provider["process_launches"],CALLS);
        assert_eq!(provider["model_loads"],if route==Route::Command && bias!=0. {CALLS}else{0});
        assert_eq!(provider["failures"],0);
    }
    if route.cached() {
        assert_eq!(cell["model_cache_hits"],CALLS);
        assert_eq!(cell["model_loads"],0);
        assert_eq!(cold_counts["model_loads"],1);
    }
    let end=b.service.after(service["calls"]+if route.service(){CALLS}else{0});
    let server=delta(end,service);
    assert_eq!(server["model_loads"],0);
    assert_eq!(server["connections"],if route==Route::Client {CALLS}else{0});
    let current=Host::read(process);
    let serving=b.service.host();
    let stop=Instant::now();
    active.stop(b).await;
    if route.cached(){ b.retire().await; }
    let release_ns=ns(stop);
    drop(active);
    let released=Host::read(process);
    let detached=b.service.host();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let rest=Host::read(process);
    let peer_rest=b.service.host();
    let series=rows.into_json();
    let single=singles.into_json();
    let cold_peer=delta(cold_server,start_service);
    check_transport(route,&cold_stats,&cold_peer,1);
    check_transport(route,&runners,&single_server,SINGLE);
    check_transport(route,&provider,&server,CALLS);
    json!({"path":format!("{route:?}"),"repetition":rep,"activation_ns":activation_ns,
        "cold_invocation_ns":cold.total,"cold_processor_ns":cold.node,
        "cold_cell":cold_counts,"cold_runner":cold_stats,"cold_server":cold_peer,
        "single":single,"single_cell":single_cell,"single_runner":runners,"single_server":single_server,
        "warmup_calls":WARMUP,"warmup_ns":warmup_ns,
        "release_ns":release_ns,"elapsed_ns":elapsed,"sustained":series,
        "cell":cell,"owner":owner_delta,"runner":provider,"server":server,
        "host":current.since(host,b.ticks),"peer":serving.since(peer,b.ticks),
        "rest_100ms_after_retirement":rest.since(released,b.ticks),
        "peer_rest_100ms_after_retirement":peer_rest.since(detached,b.ticks),
        "activation_through_rest":rest.since(before_host,b.ticks),
        "peer_through_rest":peer_rest.since(before_peer,b.ticks)})
}

async fn workload(linear:bool,performance:bool,ticks:u64)->Value {
    let root=tempfile::tempdir_in("/tmp").unwrap();
    let dir=root.path();
    let engine=Arc::new(crate::fixture::engine().await);
    let host=store::cells::local(&engine.store.pool).await.unwrap().unwrap().uid;
    engine.set_command_directory(dir).unwrap();
    cell::geist::install(&engine,host.clone(),dir.join("cell")).unwrap();
    let axis=Arc::new(Link::default());
    let _attachment=engine.behaviors.attach("axis".into(),axis.clone()).unwrap();
    let (k,bias)=if linear{(0.75,0.125)}else{(1.,0.)};
    let model=Model::dense(vec![1,1],vec![vec![k]],vec![vec![bias]]).unwrap();
    let setup=Instant::now();
    let verified=send(&engine,json!({"do":"model","task":{"Verify":model}})).await.unwrap();
    let register_ns=ns(setup);
    let artifact=verified["artifact"].as_str().unwrap().to_owned();
    let policy=json!({"weights":[[k]],"bias":[bias]});
    fs::write(dir.join("weights"),policy.to_string()).unwrap();
    fs::write(dir.join("calculator.py"),WORKER).unwrap();
    let command=machine::save(&engine,false,linear,&host).await;
    let client=machine::save(&engine,true,linear,&host).await;
    let service=Service::launch(dir,linear);
    send(&engine,json!({"do":"provider","name":"calculator","socket":dir.join("worker.sock")}))
        .await.unwrap();
    let initial=service.stats();
    assert_eq!(initial["process_launches"],1);
    assert_eq!(initial["model_loads"],u64::from(linear));
    let bench=Bench{engine:&engine,root:dir,axis,model,artifact,command,client,service,ticks};
    let paths=[Route::Command,Route::Client,Route::Service,Route::ModelGraph,
        Route::CellArtifact,Route::Prepared];
    for path in paths { equivalence(&bench,path,k,bias).await; }
    let mut reports=Vec::new();
    let mut summary=vec![];
    if performance {
        // Rotate first route and direction to expose thermal and order bias.
        for rep in 0..REPETITIONS {
            let mut order=paths;
            order.rotate_left(rep%paths.len());
            if rep%2==1 { order.reverse(); }
            for path in order {
                let record=measure(&bench,path,k,bias,rep+1).await;
                eprintln!("Completed {path:?} repetition {} of {REPETITIONS}",rep+1);
                reports.push(record);
            }
        }
        summary.extend(paths.map(|path|metrics::summarize(&reports,path)));
    }
    let observed=bench.service.stats();
    assert_eq!(observed["model_loads"],initial["model_loads"]);
    assert_eq!(observed["failures"],0);
    send(&engine,json!({"do":"provider","name":"calculator","socket":null})).await.unwrap();
    json!({"policy":policy,"echo":!linear,"artifact":bench.artifact,"register_ns":register_ns,
        "worker_ready_ns":bench.service.startup,"worker_initial":initial,"worker_total":observed,
        "equivalent_and_released":paths.len(),"measurements":reports,"worst_runs":summary})
}

pub(super) async fn equal_dispatch_outputs_and_release(performance:bool) {
    if !performance { metrics::check_summary(); }
    let ticks=if performance {
        let output=std::process::Command::new("getconf").arg("CLK_TCK").output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().parse::<u64>().unwrap()
    } else {1};
    let echo=workload(false,performance,ticks).await;
    let affine=workload(true,performance,ticks).await;
    if performance {
        let out=std::env::var_os("LINCE_GEIST_MEASUREMENT").unwrap();
        let within=metrics::prepared_budget_met(&echo,&affine);
        let report=json!({
            "version":2,"period_ns":PERIOD,"clock_ticks_per_second":ticks,"repetitions":REPETITIONS,
            "input_cycle":FIXTURE,"tolerance":TOLERANCE,"output_limit":0.5,
            "platform":std::env::consts::ARCH,
            "worker_sha256":nucleus::fact::sha256_hex(WORKER),
            "echo":echo,"affine":affine,"prepared_budget_met":within,
            "accounting":[
                "Each fixture has one persistent server. Command Client and Service use that same server.",
                "Single calls have no scheduled backlog. Each sustained block has its own absolute start and no overlapping work.",
                "Only sustained Prepared repetitions determine the controller verdict. Single-call costs and the other paths are comparisons.",
                "A cold call starts a new activation. Content-addressed host caches and the shared calculator can already be warm.",
                "A failed 50 Hz target describes that path on this fixture. It does not change a saved route or attribute time to the shell.",
                "Python stats writes are included. Counter reads between decisions contribute to subsequent lateness.",
                "Startup runs from Python source import to readiness. Worker ready includes interpreter launch.",
                "CPU counters have kernel tick resolution. Server CPU is separate from finished subprocess CPU.",
                "Host and peer peaks are lifetime VmHWM. One-shot peaks use the maximum Linux ru_maxrss through result encoding.",
                "Socket counts include frame headers. Client and server measure the same exchange at opposite ends.",
                "Frame assembly and model copies count explicit buffers only. Payload size, codec internals and kernel traffic are separate.",
                "Archive writes count durable records, including a directory sync for each new name. Kernel writes include unrelated runtime IO.",
                "Graph timing covers the Cell processor. CellArtifact reports the ordinary model call. Prepared reports the bound tick.",
                "Each path uses synthetic scheduled owner time. Real wake and backlog contribute to missed deadlines.",
                "Durations are nested and must not be added. Missing fields mean that phase is not separately instrumented."
            ]
        });
        serde_json::to_writer_pretty(fs::File::create_new(out).unwrap(),&report).unwrap();
        assert!(within,"Incomplete Prepared dispatch or sustained controller budget miss. See both workloads in the report.");
    }
}
