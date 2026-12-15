use super::*;
use engine::file_grants::{FileGrants, Mode, Origin, Scope};
use lince_files::explorer::{ExplorerDef, Root};

fn mounted(w:&mut World, sources: &[String]) -> (ItemId,String,Vec<String>) {
    let id = 90_100;
    let definition = ExplorerDef {
        roots: sources.iter().enumerate().map(|(i,s)| Root {
            name:format!("Fixture {i}").into(), source:s.clone().into(),
        }).collect(),
        ..Default::default()
    };
    let builder = w.ext::<crate::files::Installed>().unwrap().files
        .builder(lince_files::Kind::Explorer(definition));
    w.add_item(id,"Test explorer",builder);
    let uid = Pid::generate();
    crate::areas::placed(w,id,uid);
    w.build_item(id);
    let offer = workspace::inspect(w,id).unwrap();
    let folders = offer["file_roots"].as_array().unwrap();
    assert_eq!(folders.len(),sources.len());
    let catalogue = nucleus::geist::Catalogue::from_reply(
        &Request::Discover { owner:"desktop".into(), query:json!({"subject":uid.ulid()}) }, &offer);
    assert_eq!(catalogue.choices.iter().filter(|(_,c)| c["member"].as_str()
        .is_some_and(|m| m.starts_with("files/"))).count(),5*sources.len());
    for source in sources {
        assert!(!offer["file_roots"].to_string().contains(source));
        assert!(!json!(catalogue.choices).to_string().contains(source));
    }
    (id, uid.ulid(), folders.iter().map(|v| v["part"][0].as_str().unwrap().to_owned()).collect())
}

fn file(w:&World, grants:&FileGrants, intent:Intent) -> Result<Value,String> {
    assert!(files::handles(&intent));
    let call = match &intent {
        Intent::Check(call) | Intent::Apply { call,.. } => call,
        _ => unreachable!(),
    };
    let op = files::operation(w, call)?;
    files::invoke(grants,intent,op,||false)
}

pub(super) fn exercise(w:&mut World, cases:&mut Cases) {
    let root = tempfile::tempdir().unwrap();
    let read = tempfile::tempdir().unwrap();
    let grants = FileGrants::default();
    let rw = grants.mint(root.path(), Mode::ReadWrite, Scope::Folder, Origin::Picked, false).unwrap();
    let ro = grants.mint(read.path(), Mode::Read, Scope::Folder, Origin::Picked, false).unwrap();
    let (id,subject,parts) = mounted(w,&[rw.source(""),ro.source("")]);
    let request = |member:&str,index:usize,args:Value| Call {
        subject:subject.clone(),part:vec![parts[index].clone()],..desktop(&format!("files/{member}"),args)
    };
    for args in [json!({"name":"../escape"}),json!({"name":"x/y"}),json!({"name":"."}),
        json!({"name":"valid","op":"new-folder"}),json!({"name":"valid","dir":".lince-trash"})] {
        assert!(file(w,&grants,Intent::Check(request("new-file",0,args))).is_err());
    }
    let readonly = request("new-file",1,json!({"name":"refused"}));
    assert!(file(w,&grants,Intent::Check(readonly)).unwrap_err().contains("reading only"));
    assert!(!read.path().join("refused").exists());
    let mut exercise = |member:&str,args:Value| {
        let call = request(member,0,args);
        let offer = file(w,&grants,Intent::Check(call.clone())).unwrap();
        assert_eq!(offer["review"],true);
        let denied = file(w,&grants,apply(&call,json!("stale"))).unwrap_err();
        assert!(denied.contains("changed"));
        let confirmed = apply(&call,offer["guard"].clone());
        let result = file(w,&grants,confirmed.clone()).unwrap();
        assert!(file(w,&grants,confirmed).is_err());
        assert!(!result.to_string().contains(&rw.source("")));
        cases.save("files",member,json!({"kind":"reviewed Explorer operation",
            "review":true,"refusal":denied,"receipt":result["outcome"]}));
        result["outcome"].clone()
    };
    let path = root.path().join("sub");
    exercise("new-folder",json!({"name":"sub"}));
    assert!(path.is_dir());
    exercise("new-file",json!({"dir":"sub","name":"sample"}));
    assert_eq!(std::fs::read(path.join("sample")).unwrap(),Vec::<u8>::new());
    std::fs::write(path.join("sample"),b"unchanged").unwrap();
    exercise("move",json!({"entry":"sub/sample","to":"sample"}));
    assert!(!path.join("sample").exists());
    let moved = root.path().join("sample");
    assert_eq!(std::fs::read(&moved).unwrap(),b"unchanged");
    let trash = exercise("trash",json!({"entry":"sample"}));
    assert!(!moved.exists());
    let mut fake = trash["restore"].clone();
    fake["original"] = json!("other");
    assert!(file(w,&grants,Intent::Check(request("restore",0,fake))).is_err());
    exercise("restore",trash["restore"].clone());
    assert_eq!(std::fs::read(&moved).unwrap(),b"unchanged");
    let change = request("trash",0,json!({"entry":"sample"}));
    let checked = file(w,&grants,Intent::Check(change.clone())).unwrap();
    std::fs::rename(&moved,path.join("retired")).unwrap();
    std::fs::write(&moved,b"replacement").unwrap();
    assert!(file(w,&grants,apply(&change,checked["guard"].clone())).is_err());
    assert_eq!(std::fs::read(&moved).unwrap(),b"replacement");
    let checked = file(w,&grants,Intent::Check(change.clone())).unwrap();
    assert!(grants.revoke(rw));
    assert!(file(w,&grants,apply(&change,checked["guard"].clone())).is_err());
    assert_eq!(std::fs::read(&moved).unwrap(),b"replacement");
    crate::files::forget(w,&[id]);
    w.remove_item(id);
    assert!(files::operation(w,&change).is_err());
}

#[tokio::test]
async fn mounted_file_change_waits_for_review_and_commits_once_through_the_cell() {
    async fn send(stage:&mut StageDouble, engine:&engine::Engine, message:Value) -> Value {
        let request = engine.geist(None,serde_json::from_value(message).unwrap());
        tokio::pin!(request);
        tokio::time::timeout(Duration::from_secs(10),async {
            loop {
                tokio::select! {
                    answer = &mut request => break answer.unwrap(),
                    _ = tokio::time::sleep(Duration::from_millis(1)) => { stage.pump(); }
                }
            }
        }).await.unwrap()
    }

    let root = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024.,768.]);
    install_store(stage.w(),root.path());
    cell::geist::install(&engine,"local".into(),root.path().to_owned()).unwrap();
    let _desktop = attach(&engine,stage.w().poster(),false).unwrap();
    let token = engine.file_grants.mint(folder.path(),Mode::ReadWrite,Scope::Folder,Origin::Picked,false).unwrap();
    let (_,subject,part) = mounted(stage.w(),&[token.source("")]);
    let saved = send(&mut stage,&engine,json!({"do":"install","draft":{"name":"Create one note",
        "runtime":"rule","budget_ms":10000,"reads":{},"actions":[{"call":{
            "owner":"desktop","member":"files/new-file","version":1,"subject":subject,
            "part":part,"args":{"name":"one"}}}]}})).await;
    let id = &saved["binding"];
    send(&mut stage,&engine,json!({"do":"change","binding":id,"change":"enable"})).await;
    let invoke = json!({"do":"invoke","binding":id,"ticket":"create"});
    assert_eq!(send(&mut stage,&engine,invoke.clone()).await["status"],"proposed");
    let path = folder.path().join("one");
    assert!(!path.exists());
    let reviewed = send(&mut stage,&engine,json!({"do":"review","binding":id,
        "ticket":"create","accept":true})).await;
    assert_eq!(reviewed["status"],"committed");
    assert!(path.is_file());
    std::fs::write(&path,b"edited").unwrap();
    let duplicate = send(&mut stage,&engine,invoke).await;
    assert_eq!(duplicate["sequence"],reviewed["sequence"]);
    assert_eq!(std::fs::read(&path).unwrap(),b"edited");
    assert!(!duplicate.to_string().contains(&token.source("")));
}
