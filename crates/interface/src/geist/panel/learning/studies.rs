//! Edits create a draft. A trial is always a separate action on that draft.
//! Replies can supply a teacher or a transfer package without a path or an ID.
use super::*;
mod preference;
use lince_laboratory::geist::{
    control::{
        model::Model,
        train::Config,
        trial,
        worker::campaign::{self,Method},
    },
    learning::karma::offline::HingeSearch,
};

pub(super) fn controls(w: &mut World, p: NodeIdx, e: Editor, snapshot: NodeIdx) {
    accordion(w,p,"geist-campaign","Compare alternatives",move|w,p|composer(w,p,e));
    accordion(w,p,"geist-preferences","Compare two anonymous runs",move|w,p|preference::controls(w,p,e));
    accordion(w,p,"geist-reward","Train in a private simulation",move|w,p|reward(w,p,e));
    accordion(w,p,"geist-symbolic","Find a rule offline",move|w,p|symbolic(w,p,e));
    accordion(w,p,"geist-transfer","Try a controller on another feature",move|w,p|{
        transfer(w,p,e,snapshot)
    });
}

fn numeric<T: std::str::FromStr>(w:&World,id:NodeIdx,label:&str)->Result<T,String> {
    look::field_text(w,id).trim().parse().map_err(|_|format!("Check {label}"))
}

fn composer(w:&mut World,p:NodeIdx,e:Editor) {
    let example = match campaign::Request::example() {
        Ok(d)=>d,
        Err(reason)=>{e.say(w,reason);return;}
    };
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Start with one hinge. x0 is the angle in radians and x1 its speed in radians per second. Both formulas request torque in N·m. The owner limits the result. All alternatives use the same starts. The best feasible candidate gets one exam on separate starts.");
    let role = input(w,p,"Role","hinge");
    let target = input(w,p,"Target angle in radians","0");
    let horizon = input(w,p,"Decision count at 50 Hz","100");
    let tolerance = input(w,p,"Maximum final error in radians, optional","");
    let seed = input(w,p,"Experiment seed","7");
    let count = input(w,p,"Trials in each group","4");
    let seconds = input(w,p,"Maximum worker time in seconds","30");
    let steps = input(w,p,"Maximum solver steps","10000000");
    let a = input(w,p,"First rule","-x1");
    let b = input(w,p,"Second rule","-1.6*x0 - 0.4*x1");
    let method = w.signal(0usize);
    lince_controls::select(w,p,"Also compare",[
        "Just the two rules","Parallel average","Switch on angle sign","Teach from the better rule",
        "Search for a neural controller","Scale the second rule's output by half",
    ].into_iter().map(Arc::from).collect(),method);
    let epochs = input(w,p,"Learning epochs","5");
    let draft = input(w,p,"Editable experiment",&json!(example).to_string());
    look::button(w,p,"Write form to experiment",move|w|{
        let build = |w:&World|->Result<Value,String>{
            let mut r = campaign::Request::example()?;
            r.role=look::field_text(w,role).trim().to_owned();
            r.seed=numeric(w,seed,"experiment seed")?;
            r.validation=numeric(w,count,"trial count")?;
            r.withheld=r.validation;
            let goal=&mut r.problem.goal;
            goal.horizon=numeric(w,horizon,"decision count")?;
            goal.target=numeric(w,target,"target")?;
            if !goal.target.is_finite() { return Err("Use a finite target".into()); }
            if let trial::World::Hinge{target_rad,..}=&mut r.problem.world {
                *target_rad=goal.target;
            }
            if !look::field_text(w,tolerance).trim().is_empty() {
                let limit = numeric::<f64>(w,tolerance,"tolerance")?;
                if !limit.is_finite() { return Err("Use a finite tolerance".into()); }
                r.tolerance = Some(limit);
            }
            r.budget.wall_ms=numeric::<u64>(w,seconds,"time")?.saturating_mul(1000);
            r.budget.solver_steps=numeric(w,steps,"solver steps")?;
            r.nodes.clear();
            r.compare.clear();
            for (id,field) in [("First",a),("Second",b)] {
                r.add(id,Method::Rule(look::field_text(w,field).to_string()))?;
            }
            let config=||->Result<Config,String>{Ok(Config{
                epochs:numeric(w,epochs,"learning epochs")?,seed:r.seed,
                hidden:vec![8],population:8,episodes:4,..Config::default()
            })};
            let choice=match w.peek(method).unwrap_or_default() {
                1=>Some(Method::Parallel {
                    policies:vec!["First".into(),"Second".into()],
                    reducer:Model::rule("0.5*x0 + 0.5*x1",2,1)?,
                }),
                2=>Some(Method::Switch{
                    condition:Model::rule("x0",2,1)?,yes:"First".into(),no:"Second".into(),
                }),
                3=>{
                    let settings=config()?;
                    r.add("Teacher",Method::BestOf(r.compare.clone()))?;
                    r.compare.remove("Teacher");
                    Some(Method::Demonstrate{teacher:"Teacher".into(),episodes:12,config:settings})
                }
                4=>Some(Method::Optimize(config()?)),
                5=>Some(Method::Chain{
                    before:vec![],policy:"Second".into(),after:vec![Model::rule("0.5*x0",1,1)?],
                }),
                _=>None,
            };
            if let Some(extra)=choice { r.add("Alternative",extra)?; }
            Ok(json!(r))
        };
        match build(w) {
            Ok(value)=>{put(w,draft,&value);e.say(w,"Experiment updated. Estimate or run this revision.")},
            Err(reason)=>e.say(w,reason),
        }
    });
    let row=look::wrap_row(w,p);
    for (label,task) in [("Estimate cost","AdmitCampaign"),("Run experiment","Campaign")] {
        e.command(w,row,label,move|w|Ok(json!({"do":"model","task":{(task):parse(w,draft)?}})));
    }
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "The report gives each alternative's validation score, maximum applied torque, first failure  and the alternatives that trade score for cost. Only a feasible final result produces a  portable controller. Prediction-only trials stay advisory.");
}

fn extract_package(reply:&Value)->Option<&Value> {
    if reply["version"]==1 && reply["digest"].is_array()
        && reply["deployment"].is_object() && reply["example"].is_object(){return Some(reply);}
    if let Some(p)=reply.get("package").filter(|p|p.is_object()) {return Some(p);}
    ["Controller","Transfer","Campaign"].into_iter().find_map(|name|
        reply["result"][name].get("package").filter(|p|p.is_object()))
}

fn symbolic(w:&mut World,p:NodeIdx,e:Editor) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Search stiffness and damping choices against wind and compare with the passive hinge. Optionally supply a 50 Hz torque teacher using angle, speed and permitted wind torque. Only a validated rule can become a model artifact.");
    let penalty=input(w,p,"Cost of switching in joules","0.001");
    let tolerance=input(w,p,"Maximum teacher disagreement in N·m","0.005");
    let wind=w.signal(0usize);
    lince_controls::select(w,p,"Wind input",["Permit","Hide"].into_iter().map(Arc::from).collect(),wind);
    let grid=HingeSearch::default();
    let k=input(w,p,"Stiffness choices in N·m/rad",&json!(grid.stiffness_nm_per_rad).to_string());
    let c=input(w,p,"Damping choices in N·m·s/rad",&json!(grid.damping_nm_s_per_rad).to_string());
    let teacher=input(w,p,"Optional teacher","null");
    let row=look::wrap_row(w,p);
    look::button(w,row,"Use last controller",move|w|{
        if let Some(reply)=w.peek(e.reply)
            && let Some(model)=extract_package(&reply).map(|p|&p["deployment"]["model"])
                .or_else(||reply["result"]["Policy"].get("model"))
                .or_else(||reply["result"]["Settling"].get("model"))
            && model.is_object()
        { put(w,teacher,model); } else { e.say(w,"Run or verify a compatible controller first"); }
    });
    look::button(w,row,"Clear teacher",move|w|put(w,teacher,&Value::Null));
    e.command(w,p,"Search hinge rules",move|w|Ok(json!({"do":"model","task":{"OfflineRule":{"Hinge":{
        "switching_penalty_j":parse(w,penalty)?,"tolerance_nm":parse(w,tolerance)?,
        "permit_wind":w.peek(wind)==Some(0),"teacher":parse(w,teacher)?,
        "stiffness_nm_per_rad":parse(w,k)?,"damping_nm_s_per_rad":parse(w,c)?,
    }}}})));
    let seed=input(w,p,"Chair comparison seed","7");
    let epochs=input(w,p,"Neural comparison epochs","10");
    e.command(w,p,"Compare a stateful chair rule",move|w|Ok(json!({"do":"model","task":{
        "OfflineRule":{"Chair":{"seed":parse(w,seed)?,"epochs":parse(w,epochs)?}}
    }})));
}

fn transfer(w:&mut World,p:NodeIdx,e:Editor,snapshot:NodeIdx) {
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Preview against Feature channels above. Matching names and units map directly. Readings convert into training units and commands into the new owner's units. A transfer creates no authority to act.");
    let tick=input(w,p,"Owner tick in ns","1000000");
    let observed=input(w,p,"Observed latency in ns","0");
    let allowed=input(w,p,"Permitted latency in ns","1000000");
    let reads=input(w,p,"Reading conversions","{}");
    let commands=input(w,p,"Command conversions","{}");
    accordion(w,p,"geist-transfer-map","Map a changed channel",move|w,p|{
        let source=input(w,p,"Training name","angle_from_down");
        let target=input(w,p,"Target name","angle");
        let before=input(w,p,"Unit before conversion","rad");
        let after=input(w,p,"Unit after conversion","rad");
        let reverse=w.signal(0usize);
        lince_controls::select(w,p,"Direction",["Keep","Reverse"].into_iter().map(Arc::from).collect(),reverse);
        let offset=input(w,p,"Shift after conversion","0");
        let wrap=input(w,p,"Wrap period for readings, optional","");
        let row=look::wrap_row(w,p);
        for (label,reading,field) in [("Map reading",true,reads),("Map command",false,commands)] {
            look::button(w,row,label,move|w|{
                let make=||->Result<Value,String>{
                    let mut aliases=parse(w,field)?;
                    let id=look::field_text(w,source);
                    let name=look::field_text(w,target);
                    let a=look::field_text(w,before);
                    let b=look::field_text(w,after);
                    let shift=numeric::<f64>(w,offset,"offset")?;
                    let period=if look::field_text(w,wrap).trim().is_empty(){None}
                        else {Some(numeric::<f64>(w,wrap,"wrap period")?)};
                    if [id.trim(),name.trim(),a.trim(),b.trim()].contains(&"") || !shift.is_finite()
                        || period.is_some_and(|x| !reading || !x.is_finite() || x<=0.)
                    {return Err("Choose names, units and a finite shift. Only readings allow a positive wrap period.".into());}
                    aliases.as_object_mut().ok_or("Clear the invalid mapping first")?.insert(id.trim().into(),
                        json!({"target":name.trim(),"from_unit":a.trim(),"to_unit":b.trim(),
                            "reverse":w.peek(reverse)==Some(1),"offset":shift,"wrap":period}));
                    Ok(aliases)
                };
                match make(){Ok(map)=>put(w,field,&map),Err(why)=>e.say(w,why)}
            });
        }
        look::button(w,row,"Clear mappings",move|w|{
            put(w,reads,&json!({}));
            put(w,commands,&json!({}));
        });
    });
    let bytes=input(w,p,"Portable package","");
    let row=look::wrap_row(w,p);
    look::button(w,row,"Use returned package",move|w|{
        if let Some(reply)=w.peek(e.reply) && let Some(package)=extract_package(&reply) {
            put(w,bytes,package);
        } else { e.say(w,"Run an experiment or transfer a job first"); }
    });
    look::button(w,row,"Use hinge channels",move|w|match trial::World::default().snapshot() {
        Ok(value)=>{
            put(w,snapshot,&json!(value));
            put(w,reads,&json!({}));
            put(w,commands,&json!({}));
        }
        Err(reason)=>e.say(w,reason),
    });
    look::button(w,row,"Map settling job to a bounded hinge",move|w|match trial::World::default().snapshot() {
        Ok(mut value)=>{
            use std::f64::consts::PI;
            // This is a new private target contract. Do not narrow a live
            // feature's actual published range to make it appear compatible.
            value.schema.identity="Private/bounded hinge".into();
            value.schema.inputs[0].min= -PI;
            value.schema.inputs[0].max= PI;
            value.schema.inputs[1].min= -8.;
            value.schema.inputs[1].max= 8.;
            put(w,snapshot,&json!(value));
            put(w,reads,&json!({
                "angle_from_down":{"target":"angle","from_unit":"rad","to_unit":"rad"},
                "speed_about_positive_z":{"target":"rate","from_unit":"rad/s","to_unit":"rad/s"}
            }));
            put(w,commands,&json!({"hinge_torque":{"target":"torque","from_unit":"N·m","to_unit":"N·m"}}));
            e.say(w,"Private target selected. Readings must stay within ±π rad and ±8 rad/s. Try the completed settling job.");
        }
        Err(reason)=>e.say(w,reason),
    });
    let row=look::wrap_row(w,p);
    for (label,job) in [("Try current job",true),("Try package",false)] {
        e.command(w,row,label,move|w|{
            let options=json!({"tick_ns":parse(w,tick)?,"observed_latency_ns":parse(w,observed)?,
                "authorized_latency_ns":parse(w,allowed)?,"readings":parse(w,reads)?,
                "commands":parse(w,commands)?});
            let target=parse(w,snapshot)?;
            let task=if job {
                json!({"transfer_job":{"id":look::field_text(w,e.job),"target":target,"options":options}})
            } else {
                json!({"Transfer":{"source":{"Package":look::field_text(w,bytes)},
                    "target":target,"options":options}})
            };
            Ok(json!({"do":"model","task":task}))
        });
    }
}

fn reward(w:&mut World,p:NodeIdx,e:Editor) {
    use lince_laboratory::geist::control::{project::Project,train::ppo};
    look::paragraph(w,p,look::SMALL,look::MUTED,
        "Use a private hinge at 50 Hz. Search adjusts a continuous policy. PPO learns when to pass or push in either direction. Set the target in radians, then use Estimate and Start on the new job.");
    let target=input(w,p,"Target in radians","0");
    let seed=input(w,p,"Optimizer seed","7");
    let epochs=input(w,p,"Epochs","20");
    let horizon=input(w,p,"Decisions per trial","100");
    let weight=input(w,p,"Effort cost","0.001");
    let settings=input(w,p,"PPO choices and learning settings",&json!(ppo::Settings::default()).to_string());
    let row=look::wrap_row(w,p);
    for (caption,ppo) in [("Create reward search",false),("Create PPO job",true)] {
        e.command(w,row,caption,move|w|{
            let mut project = Project::new(trial::World::default())?;
            let goal=&mut project.problem.goal;
            goal.target=numeric(w,target,"target angle")?;
            goal.horizon=numeric(w,horizon,"trial length")?;
            goal.effort=numeric(w,weight,"effort cost")?;
            if let trial::World::Hinge{target_rad,..}=&mut project.problem.world { *target_rad=goal.target; }
            project.assign(Config{seed:numeric(w,seed,"seed")?,epochs:numeric(w,epochs,"epochs")?,
                hidden:vec![16],..Config::default()})?;
            let method=if ppo {
                let mut map=project.binding().clone();
                map.outputs=2;
                map.gate=Some(1);
                project.rebind(map)?;
                json!({"Ppo":parse(w,settings)?})
            }else{json!("Reward")};
            project.problem.validate()?;
            Ok(json!({"do":"train","operation":{"Create":{
                "project":project,"method":method,"lifetime":"Persistent"
            }}}))
        });
    }
}
