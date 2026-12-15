//! Exercise the Record projection and its source mutations against the same
//! private Cell. Expected identities, dates and ordering come from the seed,
//! never from a second call to the query under test.
use super::*;
use engine::record_change::{Mutation, Request as Edit, WorkField};
use management::Receipts;

fn metadata(value:&Value, reason:&str) -> Value {
    json!({"kind":"private Record","digest":nucleus::json::sha256_hex(value).unwrap(),
        "refusal":reason})
}

async fn execute(engine:&Engine, command:Action) -> Value {
    let mut args = serde_json::to_value(command).unwrap();
    let name = args.as_object_mut().unwrap().remove("action").unwrap();
    let call = json!({"owner":"engine","version":1,"member":name,"args":args});
    let mut wrong = call.clone();
    if name=="change-record" {
        wrong["args"]["request"]["mutation"]["unknown"]=json!(true);
    } else {
        wrong["args"]["unknown"]=json!(true);
    }
    assert!(send(engine,json!({"do":"offer","call":wrong,"write":true})).await.is_err());
    let draft=json!({"name":"Record fixture","runtime":"rule","reads":{},"budget_ms":30000,
        "actions":[{"call":call,"slots":{}}]});
    let binding=send(engine,json!({"do":"install","draft":draft})).await.unwrap()["binding"].clone();
    send(engine,json!({"do":"change","binding":binding,"change":"enable"})).await.unwrap();
    let invoke=json!({"do":"invoke","binding":binding,"ticket":"edit","review":true});
    assert_eq!(send(engine,invoke.clone()).await.unwrap()["status"],"proposed");
    let approval=json!({"do":"review","binding":binding,"ticket":"edit","accept":true});
    let result=send(engine,approval.clone()).await.unwrap();
    assert_eq!(result["status"],"committed");
    assert_eq!(send(engine,invoke).await.unwrap(),result);
    assert!(send(engine,approval).await.is_err());
    send(engine,json!({"do":"change","binding":binding,"change":"release"})).await.unwrap();
    assert_eq!(result["effects"].as_array().unwrap().len(),1);
    result["effects"][0].clone()
}

async fn read(
    engine:&Engine, entries:&mut Receipts, family:&str, member:&str,
    valid:Value, invalid:Value, expected:&[&str],
) {
    let q=|args:Value|json!({"do":"read","call":{"owner":"protein","member":"record",
        "version":1,"args":args}});
    let rows=send(engine,q(valid)).await.unwrap();
    let got=rows.as_array().unwrap().iter().map(|r|r["uid"].as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(got.as_slice(),expected,"{family}/{member}");
    assert!(send(engine,q(invalid)).await.is_err());
    let evidence=metadata(&rows,"invalid field or comparison under the same Record source");
    assert!(entries.insert(format!("{family}/{member}"),evidence).is_none());
}

pub(super) async fn exercise() -> Receipts {
    let (engine,_storage)=host().await;
    let mut entries=Receipts::new();
    let pool=&engine.store.pool;
    let organ=store::organs::ensure_local(pool,"http://cell").await.unwrap().uid;
    engine.set_signer(engine::trust::Signer::generate(&organ,"key")).await.unwrap();
    let make=|head:&str|Action::CreateRecord{slug:None,kind:nucleus::RecordKind::Plain,
        head:head.into(),body:String::new(),quantity:4.0};
    let source=execute(&engine,make("Zulu")).await;
    let destination=execute(&engine,make("Alpha")).await;
    let a=source["created"].as_str().unwrap();
    let b=destination["created"].as_str().unwrap();
    assert_ne!(a,b);
    assert_eq!(store::records::quantity(pool,a).await.unwrap().unwrap().to_f64(),4.);
    entries.insert("engine/create-record".into(),metadata(&source,"extra argument and replayed approval"));
    let command=|mutation|Action::ChangeRecord{request:Edit{
        id:nucleus::new_uid("op"),record_uid:a.into(),mutation}};
    let slug="private-receipt";
    let changed=execute(&engine,command(Mutation::Slug{value:Some(slug.into())})).await;
    assert_eq!(store::records::resolve_uid(pool,slug).await.unwrap().as_deref(),Some(a));
    for key in ["engine/change-record","engine.record-change/slug"] {
        entries.insert(key.into(),metadata(&changed,"extra mutation field and replayed approval"));
    }
    let change=execute(&engine,command(Mutation::Quantity{value:"14.25".into()})).await;
    assert_eq!(store::records::quantity(pool,a).await.unwrap().unwrap().to_f64(),14.25);
    entries.insert("engine.record-change/quantity".into(),metadata(&change,"extra mutation field and replayed approval"));
    for (field,key,day) in [(WorkField::Start,"start","2026-09-03"),(WorkField::Due,"due","2026-09-17")] {
        let effect=execute(&engine,command(Mutation::Work{field,value:json!(day)})).await;
        let work=store::records::get_extension(pool,a,"work").await.unwrap().unwrap();
        assert_eq!(work[key],day);
        entries.insert("engine.record-change/work".into(),metadata(&effect,"extra mutation field and replayed approval"));
    }
    let kind=store::concepts::ensure(pool,"private-predecessor").await.unwrap();
    let link=execute(&engine,command(Mutation::Assertion{
        predicate:kind.clone(),object:Some(b.into()),quantity:None,unit:None,
    })).await;
    let pair=json!({"any":[{"uid_eq":a},{"uid_eq":b}]});
    let order=|key:Value|json!({"where":[pair],"order":[key]});
    for (member,first,last) in [("asc",b,a),("desc",a,b)] {
        read(&engine,&mut entries,"orders",member,
            order(json!({(member):"head"})),order(json!({(member):"uid"})),&[first,last]).await;
    }
    for (endpoint,first,last) in [("from",a,b),("to",b,a)] {
        let edge=|higher:&str|order(json!({"link":{"higher":higher,"kind":kind}}));
        read(&engine,&mut entries,"link-endpoints",endpoint,edge(endpoint),edge("neither"),&[first,last]).await;
    }
    entries.insert("orders/link".into(),entries["link-endpoints/from"].clone());
    let predicate=|v:Value|json!({"where":[pair,v]});
    for (direction,subject) in [("in",b),("out",a),("both",a)] {
        let relation=|dir:&str|predicate(json!({"relation":{"kind":kind,"direction":dir,
            "other":if subject==a{b}else{a}}}));
        read(&engine,&mut entries,"link-directions",direction,relation(direction),relation("sideways"),&[subject]).await;
    }
    entries.insert("predicates/relation".into(),entries["link-directions/both"].clone());
    entries.insert("engine.record-change/assertion".into(),metadata(&link,"extra mutation field and replayed approval"));
    read(&engine,&mut entries,"predicates","slug_eq",predicate(json!({"slug_eq":slug})),
        predicate(json!({"slug_eq":false})),&[a]).await;
    let work=|field:&str,op:&str,date:Option<&str>|predicate(json!({"work_date":{
        "field":field,"op":op,"value":date}}));
    for (field,day) in [("start","2026-09-03"),("due","2026-09-17")] {
        read(&engine,&mut entries,"date-fields",field,work(field,"eq",Some(day)),
            work(field,"eq",Some("not-a-date")),&[a]).await;
    }
    entries.insert("predicates/work_date".into(),entries["date-fields/start"].clone());
    for (op,day) in [("eq",Some("2026-09-03")),("lt",Some("2026-09-04")),
        ("lte",Some("2026-09-03")),("gt",Some("2026-09-02")),
        ("gte",Some("2026-09-03")),("exists",None)] {
        read(&engine,&mut entries,"date-comparisons",op,work("start",op,day),
            work("invalid",op,day),&[a]).await;
    }
    entries
}
