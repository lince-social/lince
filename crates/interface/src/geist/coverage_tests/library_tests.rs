use super::*;
use lince_components::{
    castles::{CastleEntry,CastleOp,Castles},
    organ::{Inspected,Organ,OrganOp},
};

fn dispatch(w:&mut World,path:&str,args:Value) {
    let action=desktop(path,args);
    let offer=handle(w,Intent::Check(action.clone()),true).unwrap();
    assert_eq!(offer["review"],true);
    assert!(handle(w,apply(&action,json!("invalid")),true).is_err());
    let reply=handle(w,apply(&action,offer["guard"].clone()),true).unwrap();
    assert_eq!(reply["outcome"]["queued"],true);
}

pub(super) fn exercise(w:&mut World,cases:&mut Cases) {
    let castle=Castles::new(w);
    let organ=Organ::new(w);
    let id=subject(w,1).unwrap();
    let uid=nucleus::new_uid("r");
    let local=w.ext::<crate::canvas_host::balloon::LocalIds>().unwrap();
    let record=local.0.lock().unwrap().id(&uid);
    let body=store::starter_composition();
    w.set(organ.open,Some((record,Inspected::Ok{name:"Example".into(),parts:1,origin:None,bytes:body.len()})));
    w.set(organ.selection,vec![1]);
    w.set(castle.selection,vec![1]);
    castle.set_list(w,vec![CastleEntry{file:"private".into(),name:"Example".into(),items:1,bytes:75}]);
    for family in ["organ","castle"] {
        let call=desktop(family,Value::Null);
        let receipt=handle(w,Intent::Read(call.clone()),true).unwrap();
        assert_eq!(receipt["items"],json!([id]));
        if family=="organ" { assert_eq!(receipt["record"],uid); }
        else { assert_eq!(receipt["files"][0]["file"],"private"); }
        let mut invalid=call;
        invalid.subject="remote".into();
        assert!(handle(w,Intent::Read(invalid),true).is_err());
        cases.save("desktop-reads",family,json!({"kind":"library state",
            "receipt":nucleus::json::sha256_hex(&receipt).unwrap(),"refusal":"remote library"}));
    }
    for (member,args,expected) in [
        ("add",json!({"name":"Example","body":body}),OrganOp::Add{name:"Example".into(),body:body.clone()}),
        ("save",json!({"name":"New","items":[id]}),OrganOp::Save{name:"New".into(),items:vec![1]}),
        ("replace",json!({"record":uid,"name":"Changed","items":[id]}),
            OrganOp::Replace{record,name:"Changed".into(),items:vec![1]}),
    ] {
        dispatch(w,&format!("organ/{member}"),args);
        let seen=organ.take_ops();
        assert_eq!(seen,vec![expected]);
        cases.save("organ",member,json!({"kind":"Organ","queued":true,
            "receipt":nucleus::json::sha256_hex(&format!("{seen:?}")).unwrap(),
            "refusal":"wrong library guard"}));
    }
    castle.take_ops();
    for (member,args,expected) in [
        ("save",json!({"name":"Group","items":[id]}),CastleOp::Save{name:"Group".into(),items:vec![1]}),
        ("add",json!({"file":"private"}),CastleOp::Add{file:"private".into()}),
        ("delete",json!({"file":"private"}),CastleOp::Delete{file:"private".into()}),
        ("refresh",Value::Null,CastleOp::Refresh),
    ] {
        let address=format!("castle/{member}");
        dispatch(w,&address,args.clone());
        let seen=castle.take_ops();
        assert_eq!(seen,vec![expected]);
        assert!(handle(w,Intent::Check(desktop(&address,args)),true).is_err());
        castle.done(w,Ok("Private handoff".into()));
        cases.save("castle",member,json!({"kind":"Castle","queued":true,
            "receipt":nucleus::json::sha256_hex(&format!("{seen:?}")).unwrap(),
            "refusal":"wrong guard and busy library"}));
    }
}
