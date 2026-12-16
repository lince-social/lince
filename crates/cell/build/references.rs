//! Schemars disambiguates identically named types in one document with
//! suffixes. Capture the target's actual source fields or variants. Neither
//! the spelling of a suffix nor the order of $defs identifies an owner.
use super::*;

/// Keep the native payloads for the source audit. The public signature
/// never includes a private picker, credential, export path or live view.
pub(super) fn mounted(rows:&mut serde_json::Map<String,Value>) {
    for family in ["space-configuration","space-map","space-navigation","space-view",
        "simulation-native","simulation-command","fiote-voice"] {
        let row=&mut rows[family];
        let members=row["fields"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        for id in members {
            let original=row["fields"][&id].clone();
            let mut private=false;
            let fields=match (family,id.as_str()) {
                ("space-configuration","Language"|"Refresh")|("space-map","Load")
                    |("space-navigation","Route"|"Load")|("space-view","SavePoint")=>original.clone(),
                ("space-navigation","Search")=>json!({"query":original["0"]}),
                ("space-navigation","Reverse")=>json!({"point":original["0"]}),
                ("space-view","Feed"|"Paint")=>json!({}),
                ("space-configuration","Identity"|"Discovery"|"FindLan"|"Contact"|"Port"|"Budget")
                    |("space-map","Save")|("space-navigation","Save"|"Region")
                    |("space-view","Locate"|"Download")=>{private=true;json!({})}
                ("simulation-native"|"simulation-command",_)=>json!({"command":"Command"}),
                ("fiote-voice","Devices"|"EndConversation"|"Check"|"Example"|"Forget"
                    |"SaveExamples"|"Import"|"Listen"|"Read")=>{private=true;json!({})}
                _=>panic!("Classify the public fields of {family}/{id}"),
            };
            let meta=&mut row["metadata"][&id];
            meta["original"]=original;
            meta["private_preparation"]=json!(private);
            meta["form"]=json!("named");
            meta["fields"]=json!({});
            for key in fields.as_object().unwrap().keys() {
                meta["fields"][key]=json!({"optional":family=="simulation-native"});
            }
            row["fields"][&id]=fields;
        }
    }
}

fn declaration(sources:&mut Sources, path:&str, symbol:&str) -> Value {
    let source=format!("{path}::{symbol}");
    for item in sources.get(path) {
        match item {
            Item::Enum(ty) if ty.ident==symbol => {
                let style=attribute(&ty.attrs,"rename_all");
                let variants=ty.variants.iter().map(|v|attribute(&v.attrs,"rename")
                    .unwrap_or_else(||name(v.ident.to_string(),style.as_deref())))
                    .collect::<Vec<_>>();
                return json!({"source":source,"symbol":symbol,"variants":variants,
                    "tag":attribute(&ty.attrs,"tag")});
            }
            Item::Struct(ty) if ty.ident==symbol => {
                let fields=ty.fields.iter().map(|f|attribute(&f.attrs,"rename")
                    .unwrap_or_else(||f.ident.as_ref().expect("Named owner fields").to_string()))
                    .collect::<Vec<_>>();
                return json!({"source":source,"symbol":symbol,"properties":fields});
            }
            _=>{}
        }
    }
    panic!("Missing declaration {source}");
}

pub(super) fn collect(sources:&mut Sources, rows:&mut serde_json::Map<String,Value>) {
    // Use the operation type list shared with the Engine catalogue. For
    // shallow Action fields the Rust path identifies the exact child.
    let mut engine=BTreeMap::new();
    macro_rules! bind {
        ($(($family:literal, $path:literal, $symbol:literal, $ty:ty, $op:literal, $at:literal),)*) => {
            $(
                let key=stringify!($ty).replace(' ',"").replacen("engine::","crate::",1);
                engine.insert(key,($path,$symbol));
            )*
        };
    }
    nested_actions!(bind);
    for family in ["engine","engine.trust-analysis","engine.trust-claims","engine.social",
        "canvas-components","document","studio"] {
        let mut targets=json!({});
        for variants in rows[family]["fields"].as_object().unwrap().values() {
            for field in variants.as_object().unwrap().values() {
                let Some(ty)=field.as_str() else {continue;};
                let ty=ty.replace(' ',"");
                if targets.get(&ty).is_some() {continue;}
                let (path,symbol)=match (family,ty.as_str()) {
                    ("engine","nucleus::canvas::Request") => ("nucleus/src/canvas.rs","Request"),
                    ("engine","crate::record_change::Request") => ("engine/src/record_change.rs","Request"),
                    ("engine","crate::workspace_sync::Request") => ("engine/src/workspace_sync.rs","Request"),
                    ("engine","crate::karma_preview::Request") => ("engine/src/karma_preview.rs","Request"),
                    ("engine","crate::karma_habits::Input") => ("engine/src/karma_habits.rs","Input"),
                    ("engine","crate::record_creation::Draft") => ("engine/src/record_creation.rs","Draft"),
                    ("engine","Option<nucleus::transfer::public_history::Terms>") =>
                        ("nucleus/src/transfer/public_history.rs","Terms"),
                    ("engine","Option<protein::Predicate>") => ("protein-authority/src/query/predicate.rs","Predicate"),
                    ("engine",key) => match engine.get(key) {Some(v)=>*v,None=>continue},
                    ("engine.social","ask::ContactConsent") => ("nucleus/src/social/ask.rs","ContactConsent"),
                    ("engine.trust-analysis","ClaimCommand") => ("nucleus/src/trust_analysis/claims/commands.rs","Command"),
                    ("engine.trust-analysis","CustodyCommand") => ("nucleus/src/trust_analysis/custody.rs","Command"),
                    ("engine.trust-analysis","RemoteCommand") => ("nucleus/src/trust_analysis/remote.rs","Command"),
                    ("engine.trust-analysis","ServingCommand") => ("nucleus/src/trust_analysis/serving/review.rs","Command"),
                    ("engine.trust-claims","Draft") => ("nucleus/src/trust_analysis/claims/commands.rs","Draft"),
                    ("engine.trust-claims","Review") => ("nucleus/src/trust_analysis/claims/commands.rs","Review"),
                    ("canvas-components","Box<Component>") => ("nucleus/src/canvas.rs","Component"),
                    ("canvas-components","Composition") => ("nucleus/src/canvas.rs","Composition"),
                    ("studio","goals::Edit") => ("laboratory/src/geist/goals.rs","Edit"),
                    ("document",s) if s.ends_with("::Action") => {
                        let module=s.trim_end_matches("::Action");
                        assert!(module.bytes().all(|b| b.is_ascii_lowercase() || b==b'_'));
                        let path=format!("workspace/src/scene/{module}.rs");
                        targets[&ty]=declaration(sources,&path,"Action");
                        continue;
                    }
                    _=>continue,
                };
                targets[&ty]=declaration(sources,path,symbol);
            }
        }
        rows[family]["nested_shapes"]=targets;
    }
}
