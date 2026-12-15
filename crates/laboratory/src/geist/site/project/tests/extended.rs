use super::*;
use crate::geist::{
    control::{Feature, model::Model},
    site::{Planner, stock::{Boundary, Product as Output}},
};

#[test]
fn authorized_projection_is_bounded_and_continuations_are_bound_to_the_read() {
    let world = measured_billet();
    let reply = execute_ok(&Request::new(world, vec![Operation::Audit]));
    let mut query = SiteQuery {
        projection: Projection::Terrain { from: [2,3], until: [6,8] },
        task: "Review the drainage strip".into(), limit: 3, bytes: 4096,
        token_limit: 8192, reply_tokens: 1024,
    };
    let owner = [1;32];
    let head = [2;32];
    let index = SiteIndex::new(owner, head, &reply, &query, || false).unwrap();
    let page = index.page(owner, head, &query, None, false).unwrap();
    assert_eq!(page.covered, 3);
    assert!(serde_json::to_vec(&page).unwrap().len() <= query.bytes);
    assert!(!page.complete);
    let cursor = page.next;
    for (who, key) in [([3;32],head), (owner,[3;32])] {
        assert!(index.page(who,key,&query,cursor.clone(),true).is_err());
    }
    query.task.push('!');
    assert!(index.page(owner,head,&query,cursor.clone(),true).is_err());
    query.task.pop();
    let mut next = cursor;
    let mut count = 3;
    while let Some(c) = next {
        let p = index.page(owner,head,&query,Some(c),true).unwrap();
        count += p.rows.len();
        assert_eq!(p.covered,count);
        assert!(p.inspected <= 3);
        next = p.next;
    }
    assert_eq!(count,20);
}

#[test]
fn geometric_profile_and_optional_classes_never_replace_an_observed_identity() {
    let mut samples = vec![];
    for i in 0..8 {
        for (x,y) in [(-0.2,-0.2),(-0.2,0.2),(0.2,-0.2),(0.2,0.2)] {
            samples.push([1.+x,1.+y,i as f64 * 0.2]);
        }
    }
    let Operation::Observe(mut obs) = observation(20,&samples) else { unreachable!() };
    obs.source = Source::Estimated {
        source: Box::new(Source::Masked {
            source: Box::new(obs.source),
            masks: vec![Membership {
                name: "unclassified orchard object".into(),
                primitives: (1..=samples.len() as u64).collect(),
            }],
        }),
        estimator: Some(Estimator {
            version: 1, minimum_margin: 0.5,
            labels: vec!["signpost".into(),"trunk".into()],
            model: Model::rule("0, 0",8,2).unwrap(),
        }),
    };
    obs.pin.digest = obs.source.fingerprint().unwrap();
    let reply = execute_ok(&Request::new(
        World::empty("orchard", "local", 1), vec![Operation::Observe(obs)],
    ));
    let Outcome::Observed(review) = &reply.receipts[0].outcome else { unreachable!() };
    let shape = &review.profiles[0];
    assert!(shape.axis.unwrap()[2] > 0.99);
    assert!(shape.label.is_none());
    assert_eq!(shape.competing.len(), 2);
    assert_eq!(shape.slices.len(), 8);
    assert!(reply.world.parts.is_empty());
    let layer = &reply.world.observations["custom feed"];
    assert_eq!(layer.tracks.values().next().unwrap().name, "unclassified orchard object");
}

fn relocate(transaction: u64, to: u64) -> Change {
    let lot = Lot::single(42,"measured",to,Component::DryWood,1000);
    let out = Output::split(42,lot);
    Change { transaction, holder: 7, geometry: 2, until_s: 10, boundary: Boundary::Internal,
        inputs: out.from.clone(), outputs: vec![out] }
}

#[test]
fn corrections_preserve_prior_receipts_and_never_consume_a_hold_twice() {
    let start = world_with_stock(Component::DryWood,1000);
    let held = execute_ok(&Request::new(start,vec![
        Operation::Reserve { expected: 0, at_s: 1, change: relocate(1,2) },
    ]));
    let fields = [
        Quantity::Available { lot: 42, component: Component::DryWood },
        Quantity::OnHand { lot: 42, component: Component::DryWood },
        Quantity::Reserved { lot: 42, component: Component::DryWood },
        Quantity::Uncertainty { lot: 42 },
    ].into_iter().enumerate().map(|(i,quantity)| Field {
        name: format!("reading{i}"), quantity, write: None,
    }).collect::<Vec<_>>();
    let feature = held.world.feature(&fields).unwrap();
    assert_eq!([0,1,2,3].map(|i| feature.read(i).unwrap()),[0.,1.,1.,0.]);
    let moved = execute_ok(&held.next(vec![Operation::Post {
        expected: None, at_s: 2, change: relocate(1,2), edit: Geometry::default(),
    }]));
    let ledger = moved.world.ledger.as_ref().unwrap();
    let original = &ledger.postings()[0];
    let mut correction = Correction {
        prior_transaction: 1, prior_receipt: digest(original).unwrap(), evidence: [1;32],
        reason: "Destination corrected after independent weighing".into(),
        expected_ledger: ledger.revision(), at_s: 3, change: relocate(2,3), edit: Geometry::default(),
    };
    let op = Operation::CorrectStock(Box::new(correction.clone()));
    let reviewed = execute_ok(&moved.next(vec![op.clone(),op]));
    let after = reviewed.world.ledger.as_ref().unwrap();
    assert_eq!(after.postings().len(),2);
    assert_eq!(&after.postings()[0],original);
    assert_eq!(after.lot(42).unwrap().at,3);
    assert_eq!(reviewed.receipts[0].revision,reviewed.receipts[1].revision);
    let trace = reviewed.world.inspect_lot(42,&|| false).unwrap();
    assert_eq!(trace.events[1].correction.as_ref().unwrap().prior_transaction,1);
    correction.prior_receipt[0] ^= 1;
    assert!(execute(moved.next(vec![Operation::CorrectStock(Box::new(correction))]),||false).is_err());
}

#[test]
fn ranker_is_advisory_and_rejects_stale_revisions() {
    let start = measured_billet();
    let layout = Operation::Plan(Box::new(frame_brief(&start)));
    let rank = Operation::Rank(Box::new(Rank {
        step: 1, columns: Columns::LayoutV1, model: Model::rule("0",6,1).unwrap(),
    }));
    let result = execute_ok(&Request::new(start.clone(),vec![layout.clone(),rank.clone()]));
    let Outcome::Ranked(list) = &result.receipts[1].outcome else { unreachable!() };
    assert!(list.recommendation.is_some());
    assert_eq!(list.recommendation,list.baseline);
    assert_eq!(digest(&start).unwrap(), digest(&result.world).unwrap());
    let edit = Operation::Edit(Geometry::place(Part::proxy(999,"new",[9.,9.,2.],[1.;3])));
    let mut request = Request::new(start,vec![layout,edit,rank]);
    request.steps[2].after.insert(1);
    assert!(execute(request,||false).is_err());
}

#[test]
fn replan_reuses_only_valid_calculations_and_matches_clean_replay() {
    let start = Study::default();
    let mut planner = Planner::default();
    let first = planner.run(&start, ||false).unwrap();
    let repeat = planner.run(&start, ||false).unwrap();
    assert!(planner.reuse().reused_bytes > 0);
    assert_eq!(digest(&first.alternatives).unwrap(),digest(&repeat.alternatives).unwrap());
    let mut withdrawn = start.clone();
    withdrawn.trees.iter_mut().find(|t| t.id == 4).unwrap().present = false;
    let mut drain = start.clone();
    drain.drainage.insert([0,0]);
    for next in [&withdrawn,&drain] {
        let revised = planner.run(next,||false).unwrap();
        let cold = crate::geist::site::homestead(next).unwrap();
        assert_eq!(revised.expanded,cold.expanded);
        assert_eq!(revised.frontier,cold.frontier);
        assert_eq!(digest(&revised.alternatives).unwrap(),digest(&cold.alternatives).unwrap());
        assert!(planner.reuse().retained_bytes <= 16 << 20);
    }
    let request = Request::new(World::surveyed("grove",&withdrawn).unwrap(),vec![
        Operation::Replan { prior: Box::new(start),study: Box::new(withdrawn),select: None },
    ]);
    let reply = execute_ok(&request);
    let Outcome::Construction(plan) = &reply.receipts[0].outcome else { unreachable!() };
    let changed = plan.revision.as_ref().unwrap();
    assert_eq!(changed.changed_trees,[4]);
    assert!(changed.effects.iter().all(|e| !e.dependency.invalid_steps.is_empty()));
    assert!(!changed.effects.is_empty());
    assert!(plan.selected.is_none());
}

#[test]
fn capture_review_binds_a_promoted_tree_through_construction_and_offline_export() {
    let site = Study::default();
    let template = World::surveyed("surveyed plot",&site).unwrap();
    let input = Request::new(World::empty("surveyed plot",&site.registration.frame,site.grant),vec![
        Operation::SurveyTerrain(Box::new(SiteSurvey {
            frame: site.registration.frame.clone(), terrain: template.terrain.unwrap(),
            elevations: Elevations::Raster { report: [7;32], sigma_m: 0.001 },
        })),
        Operation::Observe(Box::new(Observation {
            pin: site.capture.clone(), now_ns: site.now_ns, max_age_ns: site.max_age_ns,
            match_radius_m: 0.1,
            source: Source::Views {
                registration: site.registration.clone(),
                views: crate::geist::site::synthetic_views(),
            },
        })),
    ]);
    let captured = execute_ok(&input);
    let Outcome::Observed(review) = &captured.receipts[1].outcome else { unreachable!() };
    let study = captured.world.reviewed_study(review,&site).unwrap();
    let mut stale = review.clone();
    stale.registered = None;
    assert!(captured.world.reviewed_study(&stale,&site).is_err());
    let mut missing = site.clone();
    missing.trees.clear();
    let reply = execute_ok(&captured.next(vec![Operation::FromSurvey(Box::new(missing))]));
    let Outcome::Study(first) = &reply.receipts[0].outcome else { unreachable!() };
    assert!(first.trees.iter().all(|t| t.grade == 0));
    assert!(first.trees.iter().any(|t| t.length_mm.is_none()));
    let camera = study.capture.camera.clone();
    let ridge = study.trees.iter().find(|t| t.id == 4).unwrap();
    let subject = *captured.world.observations[&camera].tracks.iter()
        .find(|(_,t)| t.primitives == ridge.primitives).unwrap().0;
    let promoted = execute_ok(&captured.next(vec![Operation::Promote(Promotion {
        camera: camera.clone(), capture: study.capture.digest, subject, part: 70,
    })]));
    let plan = |study: &Study,select| promoted.next(vec![Operation::Build {
        study: Box::new(study.clone()),select,
    }]);
    let offered = execute_ok(&plan(&study,None));
    let Outcome::Construction(build) = &offered.receipts[0].outcome else { unreachable!() };
    assert_eq!(build.source_tracks[&4],subject);
    let choice = Some(build.alternatives[0].choice);
    let mut invalid = study.clone();
    invalid.trees.iter_mut().find(|t| t.id==4).unwrap().length_mm = Some(7900);
    assert!(execute(plan(&invalid,choice),||false).is_err());
    let built = execute_ok(&plan(&study,choice));
    assert!(built.world.retired.contains(&70));
    assert!(!built.world.mask(&camera).unwrap().follows_capture(subject));
    let beam = built.world.parts.values().find(|p| p.name == "Ridge").unwrap().stock.unwrap().lot;
    assert_eq!(built.world.ledger.as_ref().unwrap().origins(beam),vec![4]);
    let mut archived = SitePackage::export([3;32],built).unwrap();
    let offline = execute_ok(&archived.draft("offline review".into(),938).unwrap());
    let ledger = offline.world.ledger.as_ref().unwrap();
    assert_eq!(ledger.origins(beam),vec![4]);
    assert!(offline.world.parts.values().all(|p| p.behavior.is_none()));
    assert!(ledger.pending().next().is_none());
    let evidence = offline.world.inspect_lot(beam,&||false).unwrap();
    assert_eq!(evidence.records[&4].timber.as_ref().unwrap().subject,subject);
    let read = |reply:&Reply, projection| {
        let query = SiteQuery {task:"Trace room".into(),projection,limit:16,bytes:16384,
            token_limit:32768,reply_tokens:4096};
        let index=SiteIndex::new([8;32],[3;32],reply,&query,||false).unwrap();
        index.page([8;32],[3;32],&query,None,false).unwrap().rows
    };
    assert!(matches!(&read(&offline,Projection::Installation)[0],
        EvidenceRow::Assessment {support:Some(_), ..}));
    assert!(matches!(&read(&offline,Projection::Construction {step:0,at_s:None})[0],
        EvidenceRow::Work {completed:true, ..}));
    assert!(read(&offline,Projection::Family {lot:beam}).iter().any(|r|
        matches!(r,EvidenceRow::FamilyLot {timber_subject:Some(s),origin:true,..} if *s==subject)));
    let ridge=offline.world.parts.values().find(|p|p.name=="Ridge").unwrap();
    let changed=execute_ok(&offline.next(vec![Operation::Edit(
        Geometry::revise(ridge,|p| p.centre_m[0]+=1.).unwrap(),
    )]));
    assert!(matches!(&read(&changed,Projection::Installation)[0],
        EvidenceRow::Assessment {support:None,changed_members:1,..}));
    let label=execute_ok(&offline.next(vec![Operation::Edit(
        Geometry::revise(ridge,|p| p.name="Roof ridge".into()).unwrap(),
    )]));
    assert!(matches!(&read(&label,Projection::Installation)[0],
        EvidenceRow::Assessment {support:Some(_),..}));
    let on_site=offline.world.construction.as_ref().unwrap().timber.iter()
        .find(|(_,t)|t.tree.protected).unwrap().0;
    assert!(offline.world.standing(*on_site));
    assert!(matches!(read(&offline,Projection::Stock{component:Component::DryWood,at_s:None})
        .iter().find(|r|matches!(r,EvidenceRow::Lot{id,..} if id==on_site)),
        Some(EvidenceRow::Lot {available_g:Some(0),standing:true,..})));
    archived.state.world.revision += 1;
    assert!(archived.draft("another review".into(),939).is_err());
}
