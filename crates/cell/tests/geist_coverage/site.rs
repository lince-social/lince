//! End-to-end site commands use a scratch Cell and the same bounded worker
//! as an interactive review. The published head and trial are distinct.
use super::{Engine, host, management::Receipts, send};
use lince_laboratory::geist::{
    self as geist,
    control::{Deployment, model::Model},
    scenarios::portable,
    site::{
        self, Digest, Study,
        earth::Densities,
        project::*,
        stock::{Boundary, Change, Component, Ledger, Location, Lot, Product as Output},
        survey::Capture,
    },
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[path = "../../../laboratory/src/geist/site/project/tests/support.rs"]
mod support;
use support::*;

fn digest(value: &impl serde::Serialize) -> Result<Digest, String> {
    serde_json::to_vec(value)
        .map(|bytes| geist::digest(&bytes))
        .map_err(|e| e.to_string())
}

fn record(out: &mut Receipts, family: &str, member: &str, receipt: &Value, reason: &str) {
    let evidence = json!({"kind":"site project through the private Cell",
        "receipt":nucleus::json::sha256_hex(receipt).unwrap(),"refusal":reason});
    assert!(
        out.insert(format!("{family}/{member}"), evidence).is_none(),
        "{member}"
    );
}

async fn command(engine: &Engine, branch: &str, op: &Value) -> Result<Value, String> {
    send(engine, json!({"do":"site","branch":branch,"operation":op})).await
}

async fn edits(engine: &Engine, out: &mut Receipts) {
    let branch = "site review";
    async fn exercise(
        engine: &Engine,
        out: &mut Receipts,
        branch: &str,
        op: Value,
        rejected: Value,
        refusal: &str,
    ) -> Value {
        let name = op["do"].as_str().unwrap();
        let error = command(engine, branch, &rejected).await.expect_err(refusal);
        assert!(!error.is_empty(), "{name}");
        let receipt = command(engine, branch, &op)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        record(out, "site-edits", name, &receipt, refusal);
        receipt
    }
    let example = exercise(
        engine,
        out,
        branch,
        json!({"do":"example"}),
        json!({"do":"example","head":null}),
        "unexpected revision on example",
    )
    .await;
    assert_eq!(example, json!(Request::example()));
    let mut invalid = example.clone();
    invalid["version"] = json!(99);
    let preview = exercise(
        engine,
        out,
        branch,
        json!({"do":"preview","input":example}),
        json!({"do":"preview","input":invalid}),
        "unknown scenario version",
    )
    .await;
    assert!(preview["parent"].is_null());
    assert_eq!(preview["frame_replay"], false);
    let candidate = &preview["candidate"];
    assert_eq!(candidate.as_str().unwrap().len(), 64);
    let inspect = json!({"do":"inspect"});
    assert!(command(engine, branch, &inspect).await.unwrap()["head"].is_null());
    let keep = json!({"do":"keep","candidate":candidate,"ticket":"adopt review"});
    assert!(command(engine, "other", &keep).await.is_err());
    let saved = exercise(
        engine,
        out,
        branch,
        keep.clone(),
        json!({"do":"keep","candidate":candidate,"ticket":""}),
        "missing approval ticket",
    )
    .await;
    assert_eq!(
        command(engine, branch, &keep).await.unwrap()["head"],
        saved["head"]
    );
    let head = &saved["head"];
    let absent = [0u8; 32];
    let state = exercise(
        engine,
        out,
        branch,
        inspect.clone(),
        json!({"do":"inspect","head":absent}),
        "unavailable revision",
    )
    .await;
    assert_eq!(state["head"], *head);
    assert_eq!(state["state"], preview["state"]);
    let archive = exercise(
        engine,
        out,
        branch,
        json!({"do":"export","format":"native","head":head}),
        json!({"do":"export","format":"native","head":absent}),
        "stale export head",
    )
    .await;
    assert_eq!(archive["data"]["state"], state["state"]);
    let draft = json!({"do":"draft","package":archive["data"],"ledger_branch":17});
    assert!(command(engine, branch, &draft).await.is_err());
    let mut tampered = draft.clone();
    tampered["package"]["state"]["world"]["owner"] = json!("forged");
    let copy = exercise(
        engine,
        out,
        "new private site",
        draft,
        tampered,
        "modified archive content",
    )
    .await;
    assert_eq!(copy["state"]["world"]["owner"], "new private site");
    assert!(copy["parent"].is_null());
    let mut query = json!({"task":"Review enclosed geometry","limit":32,"bytes":16384,
        "token_limit":8192,"reply_tokens":1024,
        "projection":{"Region":{"bounds_m":[[-5,-5,0],[6,6,4]],"centres":true,
            "extents":true,"names":false}}});
    let mut rejected = query.clone();
    rejected["limit"] = json!(0);
    let page = exercise(
        engine,
        out,
        branch,
        json!({"do":"page","query":query}),
        json!({"do":"page","query":rejected}),
        "zero page budget",
    )
    .await;
    assert_eq!(page["head"], *head);
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert!(!page.to_string().contains("Canopy"));
    let expires = chrono::Utc::now().timestamp_millis() + 60000;
    let grant =
        json!({"do":"grant","head":head,"ticket":"inspect only","query":query,"until_ms":expires});
    let mut expired = grant.clone();
    expired["until_ms"] = json!(1);
    let granted = exercise(
        engine,
        out,
        branch,
        grant.clone(),
        expired,
        "expired region grant",
    )
    .await;
    let key = &granted["grant"];
    assert_eq!(granted["replayed"], false);
    query["limit"] = json!(1);
    let mut changed = grant.clone();
    changed["query"] = query;
    assert!(command(engine, branch, &changed).await.is_err());
    let read = json!({"do":"region","grant":key});
    let region = exercise(
        engine,
        out,
        branch,
        read.clone(),
        json!({"do":"region","grant":"missing"}),
        "unavailable grant",
    )
    .await;
    // A region grant has its own principal. Its aliases must be stable on
    // replay but unlinkable to the owner's page, even for the very same part.
    let actor = nucleus::json::sha256(&("private", None::<String>, branch)).unwrap();
    let principal = nucleus::json::sha256(&(actor, key.as_str().unwrap())).unwrap();
    let owner_alias = digest(&("region/v1", actor, 1u64)).unwrap();
    let grant_alias = digest(&("region/v1", principal, 1u64)).unwrap();
    assert_ne!(grant_alias, owner_alias);
    let rows = |alias: Digest| json!([{"Region":{"alias":alias,
        "centre_m":[3.0,2.0,1.8],"extent_m":[4.0,2.0,0.2]}}]);
    assert_eq!(page["rows"], rows(owner_alias));
    assert_eq!(region["rows"], rows(grant_alias));
    assert_eq!(region["grant"], *key);
    assert_eq!(command(engine, branch, &read).await.unwrap()["rows"], region["rows"]);
    assert!(region.get("head").is_none() && region.get("revision").is_none());
    let revoked = exercise(
        engine,
        out,
        branch,
        json!({"do":"revoke","grant":key}),
        json!({"do":"revoke","grant":"missing"}),
        "unavailable grant",
    )
    .await;
    assert_eq!(revoked["revoked"], true);
    assert!(command(engine, branch, &read).await.is_err());
    assert!(command(engine, branch, &grant).await.is_err());
    let op = Operation::Edit(Geometry::place(Part::proxy(
        2,
        "Column",
        [1.; 3],
        [0.1, 0.1, 2.],
    )));
    let second = exercise(
        engine,
        out,
        branch,
        json!({"do":"continue","head":head,"operations":[op]}),
        json!({"do":"continue","head":absent,"operations":[op]}),
        "stale continuation",
    )
    .await;
    assert_eq!(second["parent"], *head);
    assert_eq!(second["state"]["world"]["parts"]["2"]["name"], "Column");
    let kept = command(
        engine,
        branch,
        &json!({"do":"keep","candidate":second["candidate"],
        "ticket":"second approval"}),
    )
    .await
    .unwrap();
    assert_ne!(kept["head"], *head);
    let restored = exercise(
        engine,
        out,
        branch,
        json!({"do":"undo","head":kept["head"],"ticket":"undo column"}),
        json!({"do":"undo","head":head,"ticket":"stale undo"}),
        "undo not based on current generation",
    )
    .await;
    assert_eq!(restored["undid"], kept["head"]);
    let now = command(engine, branch, &inspect).await.unwrap();
    assert_eq!(now["head"], restored["head"]);
    assert_eq!(now["state"], state["state"]);
}

async fn trial(engine: &Engine, input: &Request) -> Result<Reply, String> {
    let result = command(engine, "scratch", &json!({"do":"preview","input":input})).await?;
    assert!(result["parent"].is_null());
    let reply: Reply = serde_json::from_value(result["state"].clone()).unwrap();
    assert_eq!(reply.source, digest(input).unwrap());
    assert_eq!(reply.receipts.len(), input.steps.len());
    Ok(reply)
}

async fn check(
    engine: &Engine,
    out: &mut Receipts,
    input: Request,
    invalid: Request,
    reason: &str,
) -> Reply {
    let step = input.steps.last().unwrap();
    let op = json!(step.operation);
    let name = op
        .as_str()
        .unwrap_or_else(|| op.as_object().unwrap().keys().next().unwrap().as_str());
    let reply = trial(engine, &input)
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let error = trial(engine, &invalid)
        .await
        .err()
        .unwrap_or_else(|| panic!("{name} accepted {reason}"));
    assert!(!error.is_empty());
    let receipt = reply.receipts.last().unwrap();
    assert_eq!(receipt.step, step.id);
    assert_eq!(receipt.operation, digest(step).unwrap());
    record(out, "site", name, &json!(receipt), reason);
    reply
}

async fn one(
    engine: &Engine,
    out: &mut Receipts,
    world: &World,
    op: Operation,
    bad: Operation,
    reason: &str,
) -> Reply {
    check(
        engine,
        out,
        Request::new(world.clone(), vec![op]),
        Request::new(world.clone(), vec![bad]),
        reason,
    )
    .await
}

async fn generation(engine: &Engine, out: &mut Receipts) {
    let mut world = World::empty("terrace", "garden", 4);
    world.parts.insert(7, Part::proxy(7, "Tree", [24., 16., 4.], [1., 1., 2.]));
    let op = |input| Operation::Generate { request: Box::new(input) };
    let mut input = Generation {
        prompt: "A bench for the garden".into(),
        seed: 23,
        bounds_m: [[22., 10., 3.], [34., 18., 7.]],
        assets: BTreeSet::from(["bench".into()]),
        previous_recipe: None,
        recipe: None,
        guard: None,
    };
    let initial = Request::new(world.clone(), vec![op(input.clone())]);
    let offered = trial(engine, &initial).await.unwrap();
    let Outcome::Generated(offer) = &offered.receipts[0].outcome else { panic!() };
    assert!(offer.recipe.is_none());
    assert_eq!(offered.world.revision, world.revision);
    assert_eq!(offer.landmarks_m["landmark-1"], [[2., 1., 6.], [1., 2., 1.]]);
    input.guard = Some(offer.guard);
    input.recipe = Some("place bench as seat size 1.8 0.5 0.6 near landmark-1".into());
    let mut changed = input.clone();
    changed.bounds_m[1][0] += 2.;
    let reply = one(engine, out, &world, op(input), op(changed), "changed placement bounds").await;
    let Outcome::Generated(applied) = &reply.receipts[0].outcome else { panic!() };
    assert!(applied.recipe.is_some());
    let seat = &reply.world.parts[&applied.handles["seat"]];
    assert_eq!(seat.centre_m, [25.9, 16., 3.25]);
    assert_eq!(seat.extent_m, [1.8, 0.6, 0.5]);
    assert_eq!(seat.stock, None);
    assert_eq!(reply.world.parts[&7].centre_m, world.parts[&7].centre_m);
    assert_eq!(reply.world.revision, world.revision + 1);

    // A valid private request alone does not identify a saved branch. Keep
    // the original world, then advance its head while a proposal is held.
    let branch = "garden generation";
    let base = Request::new(world, vec![Operation::Audit]);
    let create = command(engine, branch, &json!({"do":"preview","input":base})).await.unwrap();
    let keep = |trial: &Value, ticket: &str| json!({
        "do":"keep","ticket":ticket,"candidate":trial["candidate"]
    });
    let saved = command(engine, branch, &keep(&create, "start garden")).await.unwrap();
    let head = &saved["head"];
    let mut proposal = json!({"do":"preview","input":initial});
    let missing = command(engine, branch, &proposal).await.unwrap_err();
    assert!(missing.contains("Refresh the current scenario"), "{missing}");
    proposal["head"] = head.clone();
    let pin = command(engine, branch, &proposal).await.unwrap();
    assert_eq!(pin["parent"], *head);
    assert_eq!(pin["state"], json!(offered));
    let revised = Operation::Edit(Geometry::place(Part::proxy(
        9, "Path", [29., 12., 3.25], [1., 2., 0.5],
    )));
    let change = command(engine, branch, &json!({
        "do":"continue","head":head,"operations":[revised]
    })).await.unwrap();
    let newer = command(engine, branch, &keep(&change, "revise garden")).await.unwrap();
    assert_ne!(newer["head"], *head);
    let stale = command(engine, branch, &proposal).await.unwrap_err();
    assert!(stale.contains("Refresh the current scenario"), "{stale}");
    proposal["head"] = newer["head"].clone();
    let substituted = command(engine, branch, &proposal).await.unwrap_err();
    assert!(substituted.contains("Refresh the original placement scene"), "{substituted}");
    let current = command(engine, branch, &json!({"do":"inspect"})).await.unwrap();
    assert_eq!(current["head"], newer["head"]);
    assert_eq!(current["state"]["world"]["parts"]["9"]["name"], "Path");
}

async fn capture(engine: &Engine, out: &mut Receipts) {
    use Operation::*;
    let empty = World::empty("installation", "orchard", 1);
    let source = rack_capture();
    let task = Request::new(
        empty.clone(),
        vec![IdentifySource(Box::new(source.clone()))],
    );
    let mut malformed = task.clone();
    malformed.steps[0].after.insert(1);
    let identified = check(
        engine,
        out,
        task,
        malformed,
        "an identification cannot depend on itself",
    )
    .await;
    let capture = source.fingerprint().unwrap();
    assert!(matches!(&identified.receipts[0].outcome,Outcome::Identified(id) if *id==capture));
    let observe = |at, grant| {
        let mut snapshot = pin(&source, "rack", at);
        snapshot.grant = grant;
        Observe(Box::new(Observation {
            pin: snapshot,
            source: source.clone(),
            now_ns: at + 2,
            max_age_ns: 4,
            match_radius_m: 0.1,
        }))
    };
    let seen = one(
        engine,
        out,
        &empty,
        observe(9, 1),
        observe(9, 2),
        "different capture grant",
    )
    .await;
    let layer = &seen.world.observations["rack"];
    let subject = *layer.tracks.keys().next().unwrap();
    let promote = |capture| {
        Promote(Promotion {
            camera: "rack".into(),
            capture,
            subject,
            part: 71,
        })
    };
    let placed = one(
        engine,
        out,
        &seen.world,
        promote(capture),
        promote([31; 32]),
        "stale source identity",
    )
    .await;
    let part = one(
        engine,
        out,
        &placed.world,
        InspectPart { part: 71 },
        InspectPart { part: 72 },
        "unknown selected part",
    )
    .await;
    assert!(matches!(part.receipts[0].outcome, Outcome::Inspected(_)));
    let revert = |subject| Revert {
        camera: "rack".into(),
        subject,
    };
    let reverted = one(
        engine,
        out,
        &placed.world,
        revert(subject),
        revert(u64::MAX),
        "missing tracked object",
    )
    .await;
    assert!(reverted.world.parts.is_empty());

    let first = trial(
        engine,
        &Request::new(empty.clone(), vec![observation(10, &[[1., 1., 1.]])]),
    )
    .await
    .unwrap();
    let original = &first.world.observations["custom feed"];
    let id = *original.tracks.keys().next().unwrap();
    let Observe(next) = observation(20, &[[0.75, 1., 1.], [1.4, 1., 1.]]) else {
        unreachable!()
    };
    let resolution = |second| {
        ReconcileCapture(Box::new(Reconciliation {
            previous: original.pin.clone(),
            incoming: (*next).clone(),
            by_primitive: BTreeMap::from([(1, Some(id)), (2, second)]),
        }))
    };
    let split = one(
        engine,
        out,
        &first.world,
        resolution(None),
        resolution(Some(id)),
        "one identity assigned to two new returns",
    )
    .await;
    assert_eq!(split.world.observations["custom feed"].tracks.len(), 2);

    let inventory = |evidence| {
        let mut stock = inventory();
        stock.items.push(MeasuredItem {
            part: 71,
            revision: 1,
            capture,
            evidence,
            lot: stock.loose.pop().unwrap(),
        });
        SurveyInventory(Box::new(stock))
    };
    let measured = one(
        engine,
        out,
        &placed.world,
        inventory([26; 32]),
        inventory([0; 32]),
        "unweighed capture cannot supply mass",
    )
    .await;
    let refreshed = trial(engine, &measured.next(vec![observe(16, 1)]))
        .await
        .unwrap();
    let mut update = measured.world.measured[&42].item.clone();
    update.revision = 2;
    update.evidence = [33; 32];
    let mut altered = update.clone();
    *altered.lot.grams.get_mut(&Component::Custom(17)).unwrap() += 1;
    let checked = one(
        engine,
        out,
        &refreshed.world,
        Reweigh(Box::new(update)),
        Reweigh(Box::new(altered)),
        "counting a new mass as the original lot",
    )
    .await;
    assert_eq!(checked.world.ledger, measured.world.ledger);
}

fn move_stock(transaction: u64, to: u64) -> Change {
    let item = Output::split(
        42,
        Lot::single(42, "measured", to, Component::DryWood, 1000),
    );
    Change {
        transaction,
        holder: 7,
        geometry: 2,
        until_s: 10,
        boundary: Boundary::Internal,
        inputs: item.from.clone(),
        outputs: vec![item],
    }
}

async fn stock(engine: &Engine, out: &mut Receipts) {
    use Operation::*;
    let initial = world_with_stock(Component::DryWood, 1000);
    let reserve = |expected| Reserve {
        expected,
        at_s: 1,
        change: move_stock(1, 2),
    };
    let held = one(
        engine,
        out,
        &initial,
        reserve(0),
        reserve(1),
        "stale opening balance",
    )
    .await;
    assert!(held.world.reservations.contains_key(&1));
    let free = one(
        engine,
        out,
        &held.world,
        Release {
            transaction: 1,
            holder: 7,
        },
        Release {
            transaction: 1,
            holder: 8,
        },
        "another custodian's reservation",
    )
    .await;
    assert!(free.world.reservations.is_empty());
    let expired = one(
        engine,
        out,
        &held.world,
        Expire { at_s: 10 },
        Expire { at_s: 0 },
        "clock moved backwards",
    )
    .await;
    assert!(expired.world.reservations.is_empty());
    let post = |transaction| Post {
        expected: None,
        at_s: 2,
        change: move_stock(transaction, 2),
        edit: Geometry::default(),
    };
    let moved = one(
        engine,
        out,
        &held.world,
        post(1),
        post(2),
        "missing lease for posting",
    )
    .await;
    let ledger = moved.world.ledger.as_ref().unwrap();
    assert_eq!(ledger.lot(42).unwrap().at, 2);
    let correction = |prior_receipt| {
        CorrectStock(Box::new(Correction {
            prior_transaction: 1,
            prior_receipt,
            evidence: [1; 32],
            reason: "Independent location check".into(),
            expected_ledger: ledger.revision(),
            at_s: 3,
            change: move_stock(2, 3),
            edit: Geometry::default(),
        }))
    };
    let corrected = one(
        engine,
        out,
        &moved.world,
        correction(digest(&ledger.postings()[0]).unwrap()),
        correction([0; 32]),
        "incorrect original posting receipt",
    )
    .await;
    let after = corrected.world.ledger.as_ref().unwrap();
    assert_eq!(after.postings().len(), 2);
    assert_eq!(after.lot(42).unwrap().at, 3);
    let traced = one(
        engine,
        out,
        &corrected.world,
        InspectLot { lot: 42 },
        InspectLot { lot: 43 },
        "missing stock lot",
    )
    .await;
    assert!(matches!(traced.receipts[0].outcome, Outcome::Traced(_)));
    let mut invalid = corrected.next(vec![Audit]);
    invalid.steps[0].after.insert(4);
    let audit = check(
        engine,
        out,
        corrected.next(vec![Audit]),
        invalid,
        "nonexistent audit dependency",
    )
    .await;
    assert!(matches!(audit.receipts[0].outcome, Outcome::Audit(_)));

    let mut start = World::empty("authored member", "orchard", 1);
    start.parts.insert(
        71,
        Part::proxy(71, "weighed member", [2.3, 1., 0.05], [4.5, 0.1, 0.1]),
    );
    start.terrain = Some(terrain());
    let load = |evidence| {
        StockModel(Box::new(ModelInventory {
            inventory: inventory(),
            bindings: vec![ModelReading {
                part: 71,
                revision: 1,
                lot: 42,
                evidence,
            }],
        }))
    };
    let opening = one(
        engine,
        out,
        &start,
        load([51; 32]),
        load([0; 32]),
        "missing independent model mass",
    )
    .await;
    let brief = harvest(&opening.world);
    let mut stale = brief.clone();
    stale.donors[0].revision = 1;
    let plan = one(
        engine,
        out,
        &opening.world,
        PlanFromParts(Box::new(brief)),
        PlanFromParts(Box::new(stale)),
        "stale donor revision",
    )
    .await;
    assert!(matches!(plan.receipts[0].outcome, Outcome::Plan(_)));
}

async fn land(engine: &Engine, out: &mut Receipts) {
    use Operation::*;
    let mut world = world_with_stock(Component::Mineral, 19_200_000);
    let ground = world.terrain.as_mut().unwrap();
    ground.heights_m[2] = 12.;
    let pin = digest(ground).unwrap();
    let grade = |expected_terrain| {
        Terrain(Box::new(Grade {
            to_m: BTreeMap::from([(2, 0.), (3, 8.)]),
            expected_terrain,
            material: Component::Mineral,
            density: Densities::default(),
            bank: 42,
            supplemental: None,
            fill_location: 2,
            pile_location: 3,
            pile_capacity_m3: 4.,
            holder: 7,
            expected_ledger: 0,
            transaction: 20,
            at_s: 3,
        }))
    };
    let changed = one(
        engine,
        out,
        &world,
        grade(pin),
        grade([0; 32]),
        "stale terrain digest",
    )
    .await;
    assert!(matches!(&changed.receipts[0].outcome,Outcome::Terrain(g) if g.fill_g==14_400_000));
    let flow = one(
        engine,
        out,
        &changed.world,
        Upstream {
            outlet: 0,
            slices: 16,
        },
        Upstream {
            outlet: 0,
            slices: 0,
        },
        "zero catchment work budget",
    )
    .await;
    assert!(matches!(flow.receipts[0].outcome, Outcome::Upstream(_)));

    let measured = measured_billet();
    let brief = frame_brief(&measured);
    let mut unavailable = brief.clone();
    unavailable.stock[0].revision = [0; 32];
    let layout = Plan(Box::new(brief));
    let offered = one(
        engine,
        out,
        &measured,
        layout.clone(),
        Plan(Box::new(unavailable)),
        "billet identity changed",
    )
    .await;
    assert!(matches!(offered.receipts[0].outcome, Outcome::Plan(_)));
    let rank = |step| {
        Rank(Box::new(site::project::Rank {
            step,
            columns: Columns::LayoutV1,
            model: Model::rule("0", 6, 1).unwrap(),
        }))
    };
    let ranked = check(
        engine,
        out,
        Request::new(measured.clone(), vec![layout.clone(), rank(1)]),
        Request::new(measured, vec![layout, rank(2)]),
        "ranking a step outside its dependencies",
    )
    .await;
    assert!(matches!(&ranked.receipts[1].outcome,Outcome::Ranked(r) if r.recommendation.is_some()));

    let site = Study::default();
    let template = World::surveyed("surveyed plot", &site).unwrap();
    let start = World::empty("surveyed plot", &site.registration.frame, site.grant);
    let ground = |report| {
        SurveyTerrain(Box::new(SiteSurvey {
            frame: site.registration.frame.clone(),
            terrain: template.terrain.clone().unwrap(),
            elevations: Elevations::Raster {
                report,
                sigma_m: 0.001,
            },
        }))
    };
    let terrain = one(
        engine,
        out,
        &start,
        ground([7; 32]),
        ground([0; 32]),
        "empty raster provenance",
    )
    .await;
    let seen = trial(
        engine,
        &terrain.next(vec![Observe(Box::new(Observation {
            pin: site.capture.clone(),
            now_ns: site.now_ns,
            max_age_ns: site.max_age_ns,
            match_radius_m: 0.1,
            source: Source::Views {
                registration: site.registration.clone(),
                views: site::synthetic_views(),
            },
        }))]),
    )
    .await
    .unwrap();
    let mut missing = site.clone();
    missing.trees.clear();
    let derive = FromSurvey(Box::new(missing));
    let derived = check(
        engine,
        out,
        seen.next(vec![derive.clone()]),
        terrain.next(vec![derive]),
        "no registered observations",
    )
    .await;
    assert!(matches!(&derived.receipts[0].outcome,Outcome::Study(s) if !s.trees.is_empty()));
    let build = |select| Build {
        study: Box::new(site.clone()),
        select,
    };
    let built = one(
        engine,
        out,
        &template,
        build(None),
        build(Some([0; 32])),
        "unknown construction selection",
    )
    .await;
    assert!(matches!(
        built.receipts[0].outcome,
        Outcome::Construction(_)
    ));
    let mut changed = site.clone();
    changed
        .trees
        .iter_mut()
        .find(|t| t.id == 4)
        .unwrap()
        .present = false;
    let revised = World::surveyed("grove", &changed).unwrap();
    let plan = |select| Replan {
        prior: Box::new(site.clone()),
        study: Box::new(changed.clone()),
        select,
    };
    let updated = one(
        engine,
        out,
        &revised,
        plan(None),
        plan(Some([0; 32])),
        "unavailable replan selection",
    )
    .await;
    assert!(
        matches!(&updated.receipts[0].outcome,Outcome::Construction(s)
        if s.revision.as_ref().unwrap().changed_trees==[4])
    );
}

async fn controls(engine: &Engine, out: &mut Receipts) {
    use Operation::*;
    let mut world = world_with_stock(Component::Glass, 2000);
    let part = Part::proxy(12, "holder", [1.; 3], [0.25; 3]);
    let mut invalid = part.clone();
    invalid.extent_m[1] = -1.;
    let created = one(
        engine,
        out,
        &world,
        Edit(Geometry::place(part)),
        Edit(Geometry::place(invalid)),
        "negative part extent",
    )
    .await;
    world = created.world;
    assert_eq!(world.parts[&12].name, "holder");
    let fields = vec![
        Field {
            quantity: Quantity::Mass { lot: 42 },
            name: "tray".into(),
            write: None,
        },
        Field {
            quantity: Quantity::Centre { part: 12, axis: 2 },
            name: "rise".into(),
            write: Some([0., 10.]),
        },
    ];
    let mut invalid = fields.clone();
    invalid[0].write = Some([0., 10.]);
    let offered = one(
        engine,
        out,
        &world,
        Offer(fields.clone()),
        Offer(invalid),
        "mass is read-only",
    )
    .await;
    let Outcome::Offered(snapshot) = &offered.receipts[0].outcome else {
        panic!("expected a channel offer")
    };
    assert_eq!(snapshot.values, [Some(2.), Some(1.)]);
    let model = Model::rule("x0 + x1", 2, 1).unwrap();
    let deployment = Deployment::direct(snapshot.schema.clone(), model, 1_000_000_000).unwrap();
    let drive = Drive(Box::new(site::project::Drive {
        fields,
        deployment,
        ticks: 3,
    }));
    let mut stale = offered.next(vec![drive.clone()]);
    stale.world.grant_epoch += 1;
    let driven = check(
        engine,
        out,
        offered.next(vec![drive]),
        stale,
        "expired field grant",
    )
    .await;
    assert_eq!(driven.world.parts[&12].centre_m, [1., 1., 7.]);
    assert_eq!(driven.world.ledger, world.ledger);

    let catalog = driven.next(vec![Drawings]);
    let mut bad = catalog.clone();
    bad.steps[0].after.insert(2);
    let templates = check(
        engine,
        out,
        catalog,
        bad,
        "missing prerequisite for template listing",
    )
    .await;
    let Outcome::Drawings(drawings) = &templates.receipts[0].outcome else {
        panic!("missing drawings")
    };
    let drawing = &drawings[0];
    let mut invalid = drawing.clone();
    invalid.horizon = 0;
    let simulated = one(
        engine,
        out,
        &world,
        Simulate(Box::new(drawing.clone())),
        Simulate(Box::new(invalid)),
        "no simulation horizon",
    )
    .await;
    let experiment = drawing.clone().resolve().unwrap();
    let mut invalid = experiment.clone();
    invalid.steps = 0;
    let result = one(
        engine,
        out,
        &world,
        Compare(Box::new(experiment)),
        Compare(Box::new(invalid)),
        "empty comparison",
    )
    .await;
    assert_eq!(
        json!(simulated.receipts[0].outcome),
        json!(result.receipts[0].outcome)
    );

    let prepared = trial(
        engine,
        &Request::new(
            World::empty("rack", "orchard", 1),
            vec![
                SurveyInventory(Box::new(inventory())),
                Edit(Geometry::place(Part::proxy(93, "rack", [1.; 3], [0.2; 3]))),
            ],
        ),
    )
    .await
    .unwrap();
    let experiment = SiteExperiment {
        program: SiteProgram::Drawing(rack_drawing()),
        fields: vec![
            Field {
                name: "deck".into(),
                quantity: Quantity::Centre { part: 93, axis: 2 },
                write: Some([0., 8.]),
            },
            Field {
                name: "load".into(),
                quantity: Quantity::Mass { lot: 42 },
                write: None,
            },
        ],
        controls: BTreeMap::from([("deck".into(), "height".into())]),
        select: None,
    };
    let mut bad = experiment.clone();
    bad.select = Some([0; 32]);
    let compared = one(
        engine,
        out,
        &prepared.world,
        CompareSite(Box::new(experiment)),
        CompareSite(Box::new(bad)),
        "unreviewed site change",
    )
    .await;
    assert!(
        matches!(&compared.receipts[0].outcome,Outcome::ComparedSite(s)
        if s.report.ordinary.frames[0].before==[22.5,1.] && s.offers.len()==1)
    );
    assert_eq!(compared.world.revision, prepared.world.revision);
}

pub(super) async fn exercise(out: &mut Receipts) {
    let (engine, _home) = host().await;
    let mut failed = Vec::new();
    macro_rules! group {
        ($name:ident) => {{
            use futures::FutureExt;
            if std::panic::AssertUnwindSafe(Box::pin($name(&engine, out)))
                .catch_unwind()
                .await
                .is_err()
            {
                failed.push(stringify!($name));
            }
        }};
    }
    group!(edits);
    group!(generation);
    group!(capture);
    group!(stock);
    group!(land);
    group!(controls);
    assert!(failed.is_empty(), "site tests failed {failed:?}");
    for name in operations() {
        assert!(
            out.contains_key(&format!("site/{name}")),
            "missing site operation {name}"
        );
    }
}
