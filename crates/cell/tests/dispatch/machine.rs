//! The command, provider and model graph share this attached native owner.
//! Standalone numerical clocks call the same owner through Feature.
use super::*;
use engine::geist::{Intent,Owner};
use lince_laboratory::geist::control::Channel;

#[derive(Default)]
pub(super) struct Axis {
    pub input:f64,
    pub level:Option<f64>,
    pub applications:u64,
    pub releases:u64,
    validation:u64,
    write:u64,
    read:u64,
}

impl Axis {
    pub fn counters(&self)->Value {
        json!({"owner_validation_ns":self.validation,"owner_apply_ns":self.write,
            "owner_applications":self.applications,"owner_releases":self.releases,
            "owner_decode_ns":self.read})
    }
}

impl Feature for Axis {
    fn schema(&self)->Result<Schema,String>{
        Ok(Schema{identity:"meter".into(),revision:1,
            inputs:vec![Channel::real("x0","1",-1.,1.)],
            outputs:vec![Channel::real("y0","1",-0.5,0.5)]})
    }
    fn identity(&self)->Option<&str>{Some("meter")}
    fn stamp(&self)->Option<u64>{Some(1)}
    fn read(&self,i:usize)->Option<f64>{(i==0).then_some(self.input)}
    fn apply(&mut self,commands:&[Command])->Result<(),String>{
        let validate=Instant::now();
        let [Command{port:0,value}]=commands else {return Err("Wrong axis".into())};
        if !(-0.5..=0.5).contains(value){return Err("Actuator limit".into())}
        self.validation+=ns(validate);
        let commit=Instant::now();
        self.level=Some(*value);
        self.applications+=1;
        self.write+=ns(commit);
        Ok(())
    }
    fn release(&mut self)->Result<(),String>{
        self.level=None;
        self.releases+=1;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Link(pub Mutex<Axis>);
#[async_trait::async_trait]
impl Owner for Link {
    async fn handle(&self,actor:Option<&str>,intent:Intent)->Result<Value,String>{
        if actor.is_some(){return Err("Fixture principal changed".into())}
        let mut axis=self.0.lock().unwrap();
        match intent {
            Intent::Describe(_) | Intent::Discover(_)=>Ok(json!({"version":1,"members":["move"]})),
            Intent::Check(_)=>Ok(json!({"guard":1,"review":false})),
            Intent::Read(_)=>Ok(json!(axis.input)),
            Intent::Apply{guard,call,..} if guard==1 && call.subject=="meter"=>{
                let start=Instant::now();
                let value=call.args["level"].as_f64().ok_or("Wrong axis format")?;
                axis.read+=ns(start);
                axis.apply(&[Command{port:0,value}])?;
                Ok(json!({"accepted":value}))
            }
            Intent::Apply{..}=>Err("Stale owner".into()),
            Intent::Release(_)=>{axis.release()?;Ok(Value::Null)}
        }
    }
}

pub(super) fn draft(processor:Value)->Value {
    let domain=json!({"number":{"min":-1.0,"max":1.0,"unit":"1"}});
    let field=json!({"domain":domain,"unit":"1","meaning":"axis","delivery":"value"});
    let mut graph=json!(nucleus::geist::graph::Graph::direct());
    graph["nodes"]=json!({"controller":{"version":1,"processor":processor,
        "inputs":{"x0":{"source":{"from":"event","path":"/x0"},
            "field":field,"disclose":true}},
        "outputs":{"y0":field}}});
    graph["exports"]=json!({"y0":{"node":"controller","port":"y0"}});
    graph["limits"]["bytes"]=json!(65536);
    graph["retain"]=json!(true);
    json!({"name":"Isolated axis","budget_ms":30000,"reads":{},"runtime":{"graph":graph},
        "result":{"read":"/model/y0"},"actions":[{
            "call":{"owner":"axis","member":"move","subject":"meter","version":1,"args":{"level":0.0}},
            "slots":{"/level":{"domain":{"number":{"min":-0.5,"max":0.5,"unit":"1"}},
                "value":{"read":"/model/y0"}}}
        }]})
}

pub(super) async fn save(engine:&Engine,client:bool,linear:bool,host:&str)->Value {
    let (name,args)=if client { ("socket","--client worker.sock") }
        else if linear { ("linear","--linear weights") } else { ("echo","") };
    let script=format!("exec python3 -IB calculator.py {args} --stats invocation.stats");
    let id=engine.act(engine::actions::Action::SaveKarmaCommand {
        target:None,expected_revision:None,slug:name.into(),head:format!("Calculator {name}"),
        configuration:nucleus::command::Command::Shell{script},
        host:None,unlimited:false,
    },None).await.unwrap().created.unwrap();
    json!({"kind":"command","uid":id,"revision":1,"host":host})
}

pub(super) struct Service {
    child:std::process::Child,
    file:PathBuf,
    pub startup:u64,
}
impl Drop for Service {
    fn drop(&mut self){let _=self.child.kill();let _=self.child.wait();}
}
impl Service {
    pub fn launch(root:&Path,linear:bool)->Self {
        let start=Instant::now();
        let mut cmd=std::process::Command::new("python3");
        cmd.current_dir(root).args(["-IB","calculator.py","--listen","worker.sock",
            "--stats","provider.stats"]).stdin(std::process::Stdio::null());
        if linear { cmd.args(["--linear","weights"]); }
        let mut service=Self{child:cmd.spawn().unwrap(),file:root.join("provider.stats"),startup:0};
        while !service.file.is_file() {
            assert!(start.elapsed()<Duration::from_secs(15));
            assert!(service.child.try_wait().unwrap().is_none(),"Calculator stopped");
            std::thread::sleep(Duration::from_millis(1));
        }
        service.startup=ns(start);
        service
    }
    pub fn stats(&self)->Stats{load(&self.file)}
    pub fn after(&self,calls:u64)->Stats{
        let start=Instant::now();
        loop {
            let v=self.stats();
            assert_eq!(v["failures"],0);
            if v["calls"]==calls{return v;}
            assert!(v["calls"]<calls && start.elapsed()<Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pub fn host(&self)->Host{Host::read(self.child.id())}
}
