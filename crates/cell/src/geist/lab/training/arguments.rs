//! The worker uses externally tagged serde requests and no JSON Schema
//! derive. Publish the named arguments separately from command discovery.
//! Matching the complete variant and moving each field to its declared
//! type makes a protocol change a compile error at the owner boundary.
use lince_laboratory::geist::control::{
    Deployment,forecast,jobs::{Lifetime,Method,Operation},model::Model,project::Project,
    train::{Config,Example},trial::Problem,worker::Task,
};
use serde_json::{Value,json};

macro_rules! signatures {
    ($owner:ident { $($variant:ident { $($field:ident:$kind:ty),+ $(,)? }),+ $(,)? }) => {{
        const _: fn($owner) = |item| match item {
            $($owner::$variant { $($field),+ } => {
                $(let _: $kind = $field;)+
            },)+
            _ => {}
        };
        let mut declared=json!({});
        $(declared[stringify!($variant)]=json!({$( (stringify!($field)):stringify!($kind) ),+});)+
        declared
    }};
}

pub(super) fn describe()->Value {
    let jobs=signatures!(Operation{
        Create{project:Box<Project>,method:Method,lifetime:Lifetime},
        CreateSettling{seed:u64,epochs:u32,lifetime:Lifetime},
        CreateForecast{data:Box<forecast::Dataset>,config:Box<Config>,method:Method,lifetime:Lifetime},
        CreateForecastLog{journal:Box<forecast::journal::Journal>,config:Box<Config>,method:Method,lifetime:Lifetime},
        CaptureForecast{capture:Box<forecast::Capture>,config:Box<Config>,method:Method,lifetime:Lifetime},
        Forecast{id:String,horizon:usize,event:Option<forecast::Event>,plan:Option<Box<forecast::Plan>>},
        TrainInForecast{id:String,project:Box<Project>,method:Method,lifetime:Lifetime,events:Vec<f64>},
        Estimate{id:String},
        Enqueue{id:String},
        Start{id:String},
        Step{id:String},
        Pause{id:String},
        Resume{id:String},
        Cancel{id:String},
        Close{id:String},
        Fork{id:String,config:Option<Config>},
        Inspect{id:String,after:u64},
        Evaluate{id:String},
        Compare{id:String,other:String},
        Export{id:String},
        Offer{id:String},
        Delete{id:String},
    });
    let methods=signatures!(Method{
        Sequence{frames:usize},
        Latent{encoder:Box<Model>},
    });
    let model=signatures!(Task{
        Infer{model:Model,input:Vec<f64>,state:Vec<f64>},
        Controller{deployment:Box<Deployment>,world:Box<super::trial::World>,
            objective:Option<super::trial::Objective>,binding_digest:String},
        Record{problem:Problem,teacher:Model,episodes:u32,seed:u64},
        Transitions{problem:Problem,teacher:Model,episodes:u32,seed:u64},
        Evaluate{model:Model,rows:Vec<Example>,config:Config},
        Label{teacher:Model,rows:Vec<Example>,config:Config},
    });
    json!({"jobs":jobs,"methods":Method::owner_arguments(methods),"model":Task::owner_arguments(model)})
}
