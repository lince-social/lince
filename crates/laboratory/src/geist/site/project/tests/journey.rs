//! Continuous F fixture. One selected plan and its actual furnishing shipment
//! survive the native publication boundary and a new process. All sources are
//! generated. No owner account, live camera or desktop is needed.
mod handoff;
use super::*;
use crate::geist::{
    adoption::Phase, archive, goals::Session, runtime::{VisitTrial,Will},
    site::{score_grove, synthetic_views},
    worker::{self as jobs, Capture as Trial, Evidence, Subject, admission},
};
use lince_journal::model::{
    Edit, query::{Fields, Grant, Server, Source as AccessSource},
};
use lince_scene::doc::{DocOp,Occurrence,Pose};
use lince_worker::{Cancel,Launcher,CHILD_COMMAND};
use serde_json::{Value,json};
use std::{env,fs,path::Path,process::Command};

const MODE:&str="LINCE_GEIST_REOPEN_PHASE";
const STORE:&str="LINCE_GEIST_REOPEN_DIRECTORY";
const ACTOR:Digest=[41;32];
const TX:Digest=[42;32];
const OWNER:&str="private measured hillside";

fn worker_at(dir:&Path) -> Launcher {
    Launcher::new(env::var_os("LINCE_GEIST_TEST_WORKER")
        .expect("Use the product suite's prebuilt worker"),vec![CHILD_COMMAND.into()],dir)
}

fn idle() {
    let p=admission::pressure();
    assert_eq!((p.active,p.reserved_bytes,p.reserved_tasks,p.reserved_cores),(0,0,0,0));
}

fn site() -> Study {
    let mut study=Study::default();
    let observations=synthetic_views();
    let mut pin=study.capture.clone();
    pin.exposure_ns=[1_500_000_000,1_500_010_000];
    pin.received_ns=1_500_020_000;
    let protected=BTreeSet::from([1,2]);
    let mut denied=pin.clone();
    denied.grant+=1;
    let first=digest(&study).unwrap();
    assert!(study.refresh(denied,2_500_000_000,&observations,&protected).is_err());
    assert_eq!(digest(&study).unwrap(),first);
    study.refresh(pin,2_500_000_000,&observations,&protected).unwrap();
    let score=score_grove(&study).unwrap();
    assert_eq!((score.matched,score.unknown_heights),(12,1));
    assert_eq!(study.trees[3].length_mm,Some(4500));
    assert!(study.trees[0].protected && study.trees[1].protected);
    study
}

fn launch(study:&Study, width:usize) -> (Reply,Trial,Vec<&'static str>) {
    let (event,events)=std::sync::mpsc::channel();
    let plan=|after:Option<std::sync::mpsc::Receiver<()>>| {
        let dir=tempfile::tempdir().unwrap();
        let request=Request::homestead(OWNER,study.clone()).unwrap();
        let response=run(&worker_at(dir.path()),&request,&Cancel::new().unwrap()).unwrap();
        // Both subprocesses can compute concurrently. Gate the independent
        // verification of the plan so the occupied result really completes
        // first in the second schedule, regardless of process wake order.
        if let Some(after)=after { after.recv().unwrap(); }
        let direct=execute_ok(&request);
        assert_eq!(digest(&direct).unwrap(),digest(&response).unwrap());
        event.send("plan").unwrap();
        response
    };
    let occupied=|| {
        let dir=tempfile::tempdir().unwrap();
        let subject=Subject::Household(Box::new(study.clone()));
        let draft=subject.draft();
        let mut session=Session::new(subject.resolve(draft.clone()).unwrap()).unwrap();
        let result=jobs::dispatch(&worker_at(dir.path()),&mut session,subject,draft,&Cancel::new().unwrap()).unwrap();
        event.send("room").unwrap();
        result
    };
    let (drawings,room)=if width==1 {
        (plan(None),occupied())
    } else {
        assert_eq!(width,2);
        std::thread::scope(|s| {
            let (ready,after)=std::sync::mpsc::channel();
            let later=s.spawn(move || plan(Some(after)));
            let first=s.spawn(move || {
                let finished=occupied();
                ready.send(()).unwrap();
                finished
            });
            (later.join().unwrap(),first.join().unwrap())
        })
    };
    drop(event);
    let delivery:Vec<_>=events.into_iter().collect();
    assert_eq!(delivery,if width==1 {["plan","room"]} else {["room","plan"]});
    (drawings,room,delivery)
}

fn projection(reply:&Reply, head:Digest, study:&Study) {
    let query=SiteQuery {
        task:"Inspect measured stems".into(),
        projection:Projection::Observations {camera:study.capture.camera.clone()},
        limit:4,bytes:8192,token_limit:8192,reply_tokens:1024,
    };
    let index=SiteIndex::new(ACTOR,head,reply,&query,||false).unwrap();
    let mut cursor=None;
    let mut count=0;
    loop {
        let page=index.page(ACTOR,head,&query,cursor,true).unwrap();
        count+=page.rows.len();
        assert!(page.inspected<=4 && page.covered==count);
        let Some(next)=page.next else { break };
        assert!(index.page([8;32],head,&query,Some(next.clone()),true).is_err());
        cursor=Some(next);
    }
    assert_eq!(count,12);
}

fn check_live(study:&Study, plan:&Reply, room:&Trial) -> BTreeMap<u64,[f64;3]> {
    let Evidence::Household(house)=&room.report.evidence else { unreachable!() };
    let Outcome::Construction(options)=&plan.receipts[0].outcome else { unreachable!() };
    let choice=&house.site.alternatives[house.index];
    assert!(options.alternatives.len()>=2);
    assert_eq!(options.alternatives[house.index].choice,digest(&(house.site.source,choice)).unwrap());
    assert!(options.selected.is_none());
    assert_eq!(choice.members[0].tree,4);
    assert_eq!(choice.members[0].offcut_mm,192);
    assert_eq!(choice.earth.bank_g,choice.earth.fill_g+choice.earth.pile_g);
    assert_eq!(house.ledger.postings().len(),choice.ledger.postings().len()+1);
    let trace=&house.visit.actual.visit;
    assert_eq!(trace.impulses,1);
    assert_eq!(trace.override_edges.len(),8);
    assert_eq!(trace.driver_rises_ns.iter().filter(|&&n|(2_700_000_000..4_000_000_000).contains(&n)).count(),4);
    assert_eq!(house.visit.difference_ns,Some(2_700_000_000));
    assert_eq!(trace.samples.len(),house.visit.ordinary.visit.samples.len());
    for (a,b) in trace.samples.iter().zip(&house.visit.ordinary.visit.samples) {
        assert_eq!((a.at_ns,a.right),(b.at_ns,b.right));
    }
    assert!(house.clock.working && house.visit.checkpoint_equal && house.visit.replay_equal);
    let first=admission::preview().unwrap();
    let second=admission::preview().unwrap();
    let before=admission::pressure();
    assert_eq!(before.active,2);
    assert!(admission::reconstruction().is_err());
    let training=Subject::Epoch(crate::geist::learning::Study::Swing {
        seed:7, epochs:1, reinforcement:false,
    });
    let draft=training.draft();
    let mut session=Session::new(training.resolve(draft.clone()).unwrap()).unwrap();
    let budget=session.remaining();
    let dir=tempfile::tempdir().unwrap();
    assert!(jobs::dispatch(&worker_at(dir.path()),&mut session,training,draft,&Cancel::new().unwrap()).is_err());
    assert_eq!(session.remaining(),budget);
    assert_eq!(admission::pressure().refused,before.refused+2);
    projection(plan,plan.source,study);
    let mut stopped=VisitTrial::reopen(&house.visit.checkpoint).unwrap();
    stopped.release();
    assert!(!stopped.sample().delivered);
    assert_eq!(stopped.finish().unwrap().visit.override_edges.len(),5);
    drop((first,second));
    idle();
    // These are editable display dimensions, independent of both the
    // contact calculation and the accounting of imported mass.
    house.inventory.iter().map(|item| {
        let size=match item.name.as_str() {
            "Clock"=>[0.22,0.10,0.34],
            "Left pendulum"|"Right pendulum"=>[0.04,0.04,1.0],
            "Lamp and controller"=>[0.18,0.18,0.24],
            "Chair frame"=>[0.46,0.48,0.88],
            _=>[0.10,0.10,0.10],
        };
        (item.lot,size)
    }).collect()
}

fn child(root:&Path,mode:&str) -> Value {
    let name=concat!(module_path!(),"::captured_site_through_a_fresh_occupied_branch_and_authorized_undo");
    let name=name.split_once("::").unwrap().1;
    let proc=Command::new(env::current_exe().unwrap()).env(MODE,mode).env(STORE,root)
        .args(["--ignored","--exact",name,"--nocapture","--test-threads=1"]).output().unwrap();
    let text=String::from_utf8_lossy(&proc.stdout);
    assert!(proc.status.success() && text.contains("1 passed"),"{text}\n{}",
        String::from_utf8_lossy(&proc.stderr));
    let mut payloads=text.lines().filter_map(|s|s.split_once("REOPENED_F ").map(|(_,tail)|tail));
    let entry=serde_json::from_str(payloads.next().expect("Missing export acknowledgement")).unwrap();
    assert!(payloads.next().is_none());
    entry
}

fn reopen(root:&Path,mode:&str) -> Value {
    if mode=="offline" {
        let mut package:SitePackage=serde_json::from_slice(&fs::read(root).unwrap()).unwrap();
        let offline=execute_ok(&package.draft("offline inspection".into(),938).unwrap());
        let past=package.state.world.ledger.as_ref().unwrap();
        let book=offline.world.ledger.as_ref().unwrap();
        assert!(offline.world.reservations.is_empty() && book.pending().next().is_none());
        assert_eq!(book.balances().unwrap(),past.balances().unwrap());
        assert_eq!(book.destinations(4),past.destinations(4));
        assert_eq!(offline.world.parts.len(),package.state.world.parts.len());
        for (&key,part) in &offline.world.parts {
            let before=&package.state.world.parts[&key];
            assert!(part.behavior.is_none());
            assert_eq!(part.stock,before.stock);
            if let Some(reference)=part.stock {
                let lot=reference.lot;
                assert_eq!(book.lot(lot),past.lot(lot));
                assert_eq!(book.origins(lot),past.origins(lot));
                assert_eq!(book.destinations(lot),past.destinations(lot));
            }
        }
        assert_eq!(digest(&offline.world.observations).unwrap(),
                   digest(&package.state.world.observations).unwrap());
        let source=digest(&package.state).unwrap();
        package.state.world.grant_epoch+=1;
        assert!(package.draft("tampered".into(),939).is_err());
        return json!({"reply":source,"head":package.head,"places":offline.world.parts.len()});
    }
    if mode=="visitor" {
        // This invocation receives only the allowlisted export address.
        let exported:Value=serde_json::from_slice(&fs::read(root).unwrap()).unwrap();
        assert_eq!(exported.as_object().unwrap().len(),4);
        assert_eq!(exported["version"],1);
        assert_eq!(exported["feasible"],true);
        assert!(exported["steps"].as_u64().unwrap()>0);
        for private in ["actor","ledger","source","trees","inventory","ticket","masks"] {
            assert!(exported.get(private).is_none());
        }
        return json!({"visitor":digest(&exported).unwrap()});
    }
    let db=root.join("site");
    let store=ModelStore::open_dir(root.join("scene").as_path()).unwrap().0;
    let branch=Branch::open_model(&db,&store).unwrap();
    let head=branch.head().unwrap();
    if mode=="before" || mode=="after" {
        let applied=mode=="after";
        assert_eq!(head.is_some(),applied);
        assert_eq!(branch.published(ACTOR,TX).unwrap(),head);
        assert_eq!(store.seen(),1+u64::from(applied));
        if !applied { assert_eq!(store.document().placements.len(),1); }
        return json!({"committed":applied,"seen":store.seen(),"head":head});
    }
    assert_eq!(mode,"owner");
    let head=head.unwrap();
    let (reply,room)=Reply::load_occupied(&branch,head).unwrap();
    let Subject::Household(study)=&room.input.subject else { unreachable!() };
    let Evidence::Household(house)=&room.report.evidence else { unreachable!() };
    let plan=&house.site.alternatives[house.index];
    let camera=&study.capture.camera;
    let pin=&reply.world.observations[camera].pin;
    assert_eq!(pin,&study.capture);
    let mask=reply.world.mask(camera).unwrap();
    assert!(!mask.follows_capture(4) && mask.follows_capture(1) && mask.pinned_to(pin));
    let ledger=reply.world.ledger.as_ref().unwrap();
    assert_eq!(ledger,&house.ledger);
    assert!(ledger.pending().next().is_none() && reply.world.reservations.is_empty());
    assert!(ledger.destinations(4).contains(&plan.members[0].lot));
    assert_eq!(store.document().placements.len(),reply.world.parts.len()+1);
    for entry in &house.inventory {
        let part=&reply.world.parts[&entry.lot];
        assert_eq!(part.centre_m,entry.at_m);
        assert_eq!(part.stock.unwrap().lot,entry.lot);
        assert_eq!(ledger.lot(entry.lot).unwrap().mass().unwrap(),entry.grams);
    }
    projection(&reply,head,study);
    let mut scopes=Server::new(1.);
    scopes.grant(store.document(),"owner",Grant::new([AccessSource::Local],Fields::ALL));
    scopes.grant(store.document(),"visitor",Grant::new([AccessSource::Local],Fields::POSE));
    let mut visible=BTreeSet::new();
    for slot in store.document().placements.keys() {
        let key=Occurrence::top(*slot);
        let private=scopes.item("owner",&key).unwrap().unwrap();
        let public=scopes.item("visitor",&key).unwrap().unwrap();
        assert_eq!(private.placed,public.placed);
        assert!(public.name.is_none() && public.definition.is_none() && public.source.is_none());
        if let Some(name)=private.name.as_deref() { visible.insert(name.to_owned()); }
    }
    for part in ["Ridge","Clock","Chair frame","Left pendulum","Right pendulum","Lamp and controller"] {
        assert!(visible.contains(part),"Missing {part}");
    }
    let visit=VisitTrial::reopen(&house.visit.checkpoint).unwrap();
    assert!(visit.sample().delivered);
    assert_eq!(visit.trace().override_edges.len(),5);
    assert_eq!(visit.finish().unwrap(),house.visit.actual);
    let source=&house.visit.actual.visit;
    let mut ordinary=VisitTrial::with_plan(Will::Welcome,source.plan.clone()).unwrap();
    ordinary.advance_to(2_699_000_000).unwrap();
    ordinary.release();
    let actual=ordinary.finish().unwrap().visit;
    assert_eq!(actual.samples,house.visit.ordinary.visit.samples);
    assert!(actual.log.is_empty() && actual.override_edges.is_empty());
    // A headless worker resumes after the native views and storage leases
    // are released. Only the immutable experiment remains.
    drop(scopes);
    drop(branch);
    drop(store);
    let scratch=tempfile::tempdir().unwrap();
    let experiment=room.input.subject.resolve(room.input.draft.clone()).unwrap();
    let mut session=Session::new(experiment).unwrap();
    let resumed=room.redispatch(&worker_at(scratch.path()),&mut session,&Cancel::new().unwrap()).unwrap();
    assert_eq!(digest(&resumed.report).unwrap(),digest(&room.report).unwrap());
    idle();
    let public=archive::public_view(&room).unwrap();
    fs::write(root.join("visitor.json"),&public).unwrap();
    let archive=SitePackage::export(head,reply.clone()).unwrap();
    fs::write(root.join("offline.json"),serde_json::to_vec(&archive).unwrap()).unwrap();
    let exported:Value=serde_json::from_slice(&public).unwrap();
    json!({"head":head,"reply":digest(&reply).unwrap(),"room":digest(&room.report).unwrap(),
           "continuation":handoff::identity(study,&house.site,house.index),
           "ledger":digest(ledger).unwrap(),"visitor":digest(&exported).unwrap(),
           "impulses":source.impulses,"flashes":4,"checkpoint_ns":"3150000000",
           "remaining_edges":source.override_edges.len()-5,"places":reply.world.parts.len(),
           "pending":0,"reservations":admission::pressure().active})
}

fn exercise(study:&Study, width:usize,phase:Phase) -> Value {
    let (plan,room,delivery)=launch(study,width);
    let extents=check_live(study,&plan,&room);
    let scratch=tempfile::tempdir().unwrap();
    let input=Request::occupied(OWNER,&room,&extents).unwrap();
    let verified=Verified::preview(&worker_at(scratch.path()),&Cancel::new().unwrap(),
        OWNER.into(),None,input.clone()).unwrap();
    let project=&verified.candidate().reply;
    assert_eq!(digest(project).unwrap(),digest(&execute_ok(&input)).unwrap());
    let temp=tempfile::tempdir().unwrap();
    let native=temp.path().join("scene");
    let journal=temp.path().join("site");
    let prior=temp.path().join("unrelated");
    fs::create_dir(&native).unwrap();
    let mut store=ModelStore::create_dir(&native,Document::new()).unwrap();
    let marker=Request::new(World::empty("other work","metres",1),
        vec![Operation::Edit(Geometry::place(Part::proxy(101,"Unrelated",[30.,0.,0.],[1.;3])))]);
    {
        let mut branch=Branch::open_model(&prior,&store).unwrap();
        execute_ok(&marker).review_model(&marker,&branch,&store,None,ACTOR,[40;32]).unwrap()
            .keep(&mut branch,&mut store,|_,_|Ok(())).unwrap();
    }
    let before=store.document().clone();
    let mut branch=Branch::open_model(&journal,&store).unwrap();
    let review=verified.review_occupied(&branch,&store,ACTOR,TX,&room,&extents).unwrap();
    let mut withdrawn=study.clone();
    withdrawn.trees[3].revision+=1;
    withdrawn.trees[3].present=false;
    assert!(review.keep(&mut branch,&mut store,&withdrawn,|_,_|panic!("stale source")).is_err());
    assert!(review.keep(&mut branch,&mut store,study,|_,_|Err("revoked role".into())).is_err());
    assert!(branch.head().unwrap().is_none());
    assert_eq!(store.document(),&before);
    let alternative=execute_ok(&Request::new(World::surveyed(OWNER,&withdrawn).unwrap(),
        vec![Operation::Replan {prior:Box::new(study.clone()),study:Box::new(withdrawn),select:None}]));
    let Outcome::Construction(replanned)=&alternative.receipts[0].outcome else { unreachable!() };
    assert_eq!(replanned.revision.as_ref().unwrap().changed_trees,[4]);
    assert!(replanned.selected.is_none() && !replanned.revision.as_ref().unwrap().effects.is_empty());
    drop(alternative);
    branch.interrupt_at(phase);
    let failed=review.keep(&mut branch,&mut store,study,|m,ops| {
        assert!(!ops.is_empty() && m.actor==ACTOR && m.transaction==TX);
        for product in [Product::Ledger,Product::Journal,Product::Binding,Product::Scene,Product::State] {
            assert!(m.products.contains_key(&product));
        }
        Ok(())
    }).unwrap_err();
    assert!(failed.starts_with("interrupted"));
    assert!(branch.head().is_err());
    drop(branch);
    drop(store);
    assert!(Branch::open(&journal).is_err());
    let committed=phase==Phase::AfterJournal;
    let recovery=child(temp.path(),if committed {"after"} else {"before"});
    assert_eq!(recovery["committed"],committed);
    let mut store=ModelStore::open_dir(&native).unwrap().0;
    let mut branch=Branch::open_model(&journal,&store).unwrap();
    let head=review.keep(&mut branch,&mut store,study,|_,_|Ok(())).unwrap();
    assert_eq!(review.keep(&mut branch,&mut store,study,|_,_|panic!("duplicate")).unwrap(),head);
    assert_eq!(branch.published(ACTOR,TX).unwrap(),Some(head));
    assert_eq!(store.seen(),2);
    for (slot,part) in &before.placements { assert_eq!(store.document().placements.get(slot),Some(part)); }
    drop(branch);
    drop(store);
    let owner=child(temp.path(),"owner");
    let viewer=child(&temp.path().join("visitor.json"),"visitor");
    let exported=child(&temp.path().join("offline.json"),"offline");
    assert_eq!(exported["reply"],owner["reply"]);
    assert_eq!(exported["head"],owner["head"]);
    assert_eq!(exported["places"],owner["places"]);
    assert_eq!(viewer["visitor"],owner["visitor"]);
    assert_eq!(owner["head"],json!(head));
    assert_eq!(owner["reply"],json!(digest(project).unwrap()));
    assert_eq!(owner["room"],json!(digest(&room.report).unwrap()));
    let mut store=ModelStore::open_dir(&native).unwrap().0;
    let mut branch=Branch::open_model(&journal,&store).unwrap();
    let undo=NativeReview::undo(&branch,&store,head,ACTOR,[43;32]).unwrap();
    if committed {
        let restored=undo.keep(&mut branch,&mut store,|_,_|Ok(())).unwrap();
        assert!(branch.manifest(restored).unwrap().products.contains_key(&Product::Empty));
        assert_eq!(store.document(),&before);
    } else {
        let (&slot,part)=store.document().placements.iter().find(|(slot,p)|
            !before.placements.contains_key(*slot) && p.pose!=Pose::IDENTITY).unwrap();
        let from=part.pose;
        store.accept(&Edit { actor:None,request:"intervening edit".into(),
            ops:vec![DocOp::Move {slot,from,to:Pose::IDENTITY}] }).unwrap();
        assert!(undo.keep(&mut branch,&mut store,|_,_|panic!("stale undo")).is_err());
        assert_eq!(branch.head().unwrap(),Some(head));
        assert_eq!(store.document().placements[&slot].pose,Pose::IDENTITY);
    }
    idle();
    json!({"workers":width,"delivery":delivery,
        "recovery":recovery,"owner":owner,"exported":exported,
        "undo":if committed {"applied"} else {"conflict"}})
}

#[test]
#[ignore = "prebuilt isolated workers and fresh-process scenario suite"]
fn captured_site_through_a_fresh_occupied_branch_and_authorized_undo() {
    if let Some(mode)=env::var_os(MODE) {
        let dir=env::var_os(STORE).unwrap();
        println!("REOPENED_F {}",reopen(Path::new(&dir),mode.to_str().unwrap()));
        return;
    }
    let refreshed=site();
    let (study, mounted)=match env::var_os("LINCE_GEIST_HILLSIDE_HANDOFF") {
        Some(path) => {
            let (study, receipt)=handoff::consume(Path::new(&path));
            assert_eq!(study.capture.digest,refreshed.capture.digest);
            (study,Some(receipt))
        }
        None => (refreshed,None),
    };
    let first=exercise(&study,1,Phase::BeforeJournal);
    let second=exercise(&study,2,Phase::AfterJournal);
    for key in ["room","reply","ledger","places","visitor","continuation"] {
        assert_eq!(first["owner"][key],second["owner"][key],"Schedule changed {key}");
    }
    if let Some(ref receipt)=mounted {
        assert_eq!(receipt["continuation"],first["owner"]["continuation"],
            "Occupied replay changed the plan selected in the mounted editor");
    }
    println!("GEIST_JOURNEY {}",json!({"kind":"occupied","source":"generated calibrated views",
        "mounted":mounted,
        "calibration":study.calibration,"source_digest":study.capture.digest,
        "schedules":[first,second],"idle":admission::pressure().active==0}));
}
