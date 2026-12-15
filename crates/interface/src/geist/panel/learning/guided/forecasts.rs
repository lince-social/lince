use super::*;
use lince_laboratory::geist::control::{
    forecast::{Candidate,Capture,Goal,Plan,Reference,Step,journal::Journal},
    model::Model,project::Project,
};

pub fn journal(w:&mut World,p:NodeIdx,e:Editor,snapshot:NodeIdx,recorded:NodeIdx){
    note(w,p,"Use the feature channels above. Enter one line per observation. Write the episode number, timestamp in nanoseconds and readings, then -> and the actual applied levels. End an episode with readings only. Start a new episode after a reset. These rows stay marked as manual.");
    let text=input(w,p,"Observations","");
    let source=input(w,p,"Source of the measurements","");
    let uncertainty=input(w,p,"Timestamp uncertainty in ns","0");
    let ordinary=input(w,p,"Ordinary action levels","0");
    let period=input(w,p,"Fixed interval in ns, blank for irregular timing","");
    button(w,p,e,"Show an irregular example",move|w|{
        let schema=Schema {
            identity:"Opening".into(),revision:1,inputs:vec![Channel::real("level","m",0.,2.)],
            outputs:vec![Channel::real("flow","m/s",-2.,2.)],
        };
        let s=Snapshot{schema,values:vec![Some(0.)]};
        copy(w,snapshot,&json!(s))?;
        let mut rows=String::new();
        for episode in 1..=12 {
            let x=f64::from(episode)*0.05;
            rows.push_str(&format!("{episode} 0 {x} -> 1\n{episode} 1000000000 {} -> -1\n{episode} 1500000000 {}\n",x+1.,x+0.5));
        }
        w.set_field_text(text,&rows);
        w.set_field_text(source,"Illustrative flow readings entered by hand");
        w.set_field_text(ordinary,"0");
        w.set_field_text(period,"");
        Ok(())
    });
    button(w,p,e,"Prepare annotated journal",move|w|{
        let s:Snapshot=serde_json::from_value(parse(w,snapshot)?).map_err(|e|e.to_string())?;
        let annotation=look::field_text(w,source);
        let values=look::field_text(w,text);
        let interval=if look::field_text(w,period).trim().is_empty(){None}else{Some(field(w,period)?)};
        if values.len()>65536 {
            return Err("Use a file import for tables above 64 KiB".into());
        }
        let log=Journal::annotated(s.schema,numbers(w,ordinary)?,interval,
            field(w,uncertainty)?,annotation.trim(),&values)?;
        copy(w,recorded,&json!(log))?;
        e.say(w,"Journal prepared. Use direct prediction and Use journal. Choose a horizon within the recorded episodes.");
        Ok(())
    });
}

#[derive(Clone,Copy)]
pub struct ForecastForm {
    pub native:NodeIdx,pub plan:NodeIdx,pub reference:NodeIdx,pub trials:NodeIdx,
    pub config:NodeIdx,pub horizon:NodeIdx,pub event:NodeIdx,pub encoder:NodeIdx,pub method:NodeIdx,
}

impl ForecastForm {
    pub fn show(self,w:&mut World,p:NodeIdx,e:Editor){
        note(w,p,"Configure a private capture and an independent reference search together. Choose an actuator and horizon before collecting observations. Forecasts can decline unfamiliar starts or actions. The private owner always rechecks the proposals.");
        let world=w.signal(0usize);
        lince_controls::select(w,p,"Environment",["Pendulum","Floating board"].into_iter().map(Arc::from).collect(),world);
        let behavior=w.signal(0usize);
        lince_controls::select(w,p,"Capture behavior",["Vary applied levels","Ordinary behavior","Custom teacher"].into_iter().map(Arc::from).collect(),behavior);
        let fit=w.signal(0usize);
        lince_controls::select(w,p,"Predictor",["Direct","Frozen features and readout"].into_iter().map(Arc::from).collect(),fit);
        let equation=input(w,p,"Teacher using position x0 and speed x1","-x0 - 0.3*x1");
        let episodes=input(w,p,"Independent captures","24");
        let length=input(w,p,"Boundaries per capture","80");
        let horizon=input(w,p,"Forecast length","8");
        let pulse=input(w,p,"Duration of each candidate pulse in steps","1");
        let seed=input(w,p,"Capture seed","7");
        let epochs=input(w,p,"Training epochs","20");
        let tolerance=input(w,p,"Maximum position error in rad or m","0.05");
        button(w,p,e,"Set up trials",move|w|{
            let hover=w.peek(world)==Some(1);
            let environment=if hover {trial::World::hover()} else {trial::World::default()};
            let mut project=Project::new(environment)?;
            let n=field::<u32>(w,horizon)?;
            let count=field::<u32>(w,length)?;
            let pulse=field::<u32>(w,pulse)?;
            let limit=field::<f64>(w,tolerance)?;
            let series=field::<u32>(w,episodes)?;
            if !(1..=1024).contains(&n) || !(1..=n).contains(&pulse) || count<n
                || series<3 || series.saturating_mul(count)>65536 || !(0.0..=1e4).contains(&limit)
            {
                return Err("Use 3 or more episodes, up to 65536 measured steps and a horizon of 1 to 1024".into());
            }
            let cfg=Config {seed:field(w,seed)?,epochs:field(w,epochs)?,..Config::default()};
            cfg.validate()?;
            project.problem.goal.horizon=n;
            let snapshot=project.snapshot()?;
            let mut problem=project.problem.clone();
            problem.goal.horizon=count;
            let varying=if hover {"m0=m0+0.23;2+3*sin(m0)"}else{"m0=m0+0.23;0.6*sin(m0)"};
            let teacher=match w.peek(behavior).unwrap_or_default() {
                1=>None,
                2=>Some(Model::rule(look::field_text(w,equation).trim(),2,1)?),
                _=>Some(Model::rule(varying,2,1)?),
            };
            let capture=Capture{problem,teacher,episodes:series,seed:cfg.seed};
            let actions=if hover {[("Passive",0.),("Support",1.962),("Lift",4.)]}
                else {[("Passive",0.),("Negative",-0.25),("Positive",0.25)]};
            let candidates=actions.into_iter().map(|(label,level)|Candidate {
                label:label.into(),
                steps:(0..n).map(|i|Step {
                    duration_ns:project.binding().period_ns,events:vec![],
                    action:vec![if i<pulse {level} else {0.}],
                }).collect(),
            }).collect();
            let target=project.problem.goal.target;
            let plan=Plan {
                generation:snapshot.schema.digest()?,start_id:Reference::start_id(&project.problem)?,
                start:snapshot.values.into_iter().collect::<Option<_>>().ok_or("Missing private reading")?,
                memory:vec![],effort:0.01,minimum_validation_episodes:1,candidates,
                goals:vec![Goal{port:0,target,min:-3.,max:3.,weight:1.,terminal_weight:1.,max_error:limit}],
            };
            let encoder=if hover {Model::rule("x0,x1,x2,x0-x2",3,4)?}
                else {Model::rule("sin(x0),cos(x0),x1,x2,x3",4,5)?};
            let method=if w.peek(fit)==Some(1) {json!({"Latent":{"encoder":encoder}})}
                else {json!("Demonstrations")};
            for (id,data) in [
                (self.native,json!(capture)),(self.plan,json!(plan)),(self.reference,json!(project)),
                (self.trials,json!(3)),(self.horizon,json!(n)),(self.config,json!(cfg)),(self.method,method),
                (self.event,json!({"port":0,"threshold":target})),(self.encoder,json!(encoder)),
            ] {copy(w,id,&data)?;}
            e.say(w,"Ready. Capture and create the job, then Start. After completion rank the plans and verify them against the owner.");
            Ok(())
        });
    }
}
