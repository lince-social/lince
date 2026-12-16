//! Mount real panels. Check the exact typed outbox and review guard, then
//! send safe requests to an isolated Cell. No real device or provider is used.
use super::*;
use lince_content::{
    bus::{Body, Envelope, Receipt, Reply, Request as Bus},
    rows::Role,
    vocab::Lod,
};
use lince_map::{Camera, Coordinate};
use lince_spaces::{
    configuration::{
        Panel,
        model::{self, Request as Config},
    },
    map::{
        self,
        castle::{self, Castle, Task},
        navigation::{self, Command as Nav},
    },
};
use std::path::Path;
mod owners;
use owners::Private;

const ITEM: ItemId = 93;

fn stage(dir: &Path) -> StageDouble {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d = StageDouble::new(content, block, [1600., 1800.]);
    install_store(d.w(), dir);
    d
}
fn attach(d: &mut StageDouble, button: &str) {
    d.place(ITEM, [0., 0.], [1560., 1750.], Lod::Live);
    d.attach();
    d.pump();
    let arm = d
        .find(Role::Button, button)
        .expect("Missing local-only button");
    assert!(
        control::catalog(d.w(), ITEM)
            .unwrap()
            .iter()
            .all(|c| c.node != arm)
    );
}

fn take(w: &mut World, prefix: &str) -> (u64, Arc<str>) {
    let jobs = w
        .store
        .out
        .drain(..)
        .filter_map(|r| match r {
            Bus::Run { id, spec, .. } if spec.starts_with(prefix) => Some((id, spec)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(jobs.len(), 1, "expected one native request to {prefix}");
    jobs.into_iter().next().unwrap()
}
fn respond(w: &mut World, id: u64, result: crate::adapter::runs::Outcome) {
    w.apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Receipt(Receipt::Done { id, result }),
    });
    w.flush();
}

fn check(d: &mut StageDouble, cases: &mut Cases, member: &str, args: Value) -> (u64, Arc<str>) {
    let (family, name) = member.split_once('/').unwrap();
    let prefix = match family {
        "space-configuration" => model::PREFIX,
        "space-map" => map::PREFIX,
        "space-navigation" => navigation::PREFIX,
        "space-view" => castle::VIEW,
        _ => unreachable!(),
    };
    let w = d.w();
    let call = Call {
        subject: subject(w, ITEM).unwrap(),
        ..desktop(member, args)
    };
    if call.args.is_null() {
        w.store.cell_sources.insert(ITEM, "different-cell".into());
        assert!(handle(w, Intent::Check(call.clone()), true).is_err());
        w.store.cell_sources.remove(&ITEM);
        let other = if member == "space-configuration/Identity" {
            "space-configuration/Budget"
        } else {
            "space-configuration/Identity"
        };
        assert!(
            handle(
                w,
                Intent::Check(Call {
                    member: other.into(),
                    ..call.clone()
                }),
                true
            )
            .is_err()
        );
    }
    let checked = handle(w, Intent::Check(call.clone()), true)
        .unwrap_or_else(|e| panic!("checking {member}: {e}"));
    assert_eq!(checked["review"], true);
    let guard = checked["guard"].clone();
    assert!(guard.is_string());
    let mut altered = call.clone();
    altered.args["unreviewed"] = json!(1);
    assert!(handle(w, Intent::Check(altered), true).is_err());
    assert!(handle(w, apply(&call, json!("superseded")), true).is_err());
    let mut old = apply(&call, guard.clone());
    if let Intent::Apply { expires_at_ms, .. } = &mut old {
        *expires_at_ms = 0;
    }
    assert!(handle(w, old, true).is_err());
    assert!(
        !w.store
            .out
            .iter()
            .any(|r| matches!(r,Bus::Run{spec,..} if spec.starts_with(prefix))),
        "review sent {member} before approval"
    );
    let reply = handle(w, apply(&call, guard.clone()), true).unwrap();
    assert_eq!(reply["outcome"]["queued"], true);
    assert_eq!(reply["outcome"]["member"], member);
    assert!(
        !serde_json::to_string(&(&call, &checked, &reply))
            .unwrap()
            .contains("private-fixture")
    );
    assert!(handle(w, apply(&call, guard), true).is_err());
    w.flush();
    let (id, spec) = take(w, prefix);
    let sent: Value = serde_json::from_str(&spec[prefix.len()..]).unwrap();
    if family == "space-configuration" {
        let tag = if name == "FindLan" {
            "find_lan".into()
        } else {
            name.to_lowercase()
        };
        assert_eq!(sent["operation"], tag);
    } else {
        assert!(
            sent == name || sent.get(name).is_some(),
            "wrong operation sent for {member}"
        );
    }
    cases.save(
        family,
        name,
        json!({
            "kind":"mounted Space with typed native request",
            "receipt":nucleus::json::sha256_hex(&(&call,&reply)).unwrap(),
            "review":true,"queued":true,
            "refusal":"Extra fields, stale or expired review and repeated delivery were refused",
        }),
    );
    (id, spec)
}

fn prepare(d: &mut StageDouble, button: &str, private: impl FnOnce(&mut World)) {
    d.click(Role::Button, button).unwrap();
    let w = d.w();
    let scope = w.items[&ITEM].scope.unwrap();
    w.within(scope, private);
}

async fn configuration(dir: &Path, host: &mut Private, cases: &mut Cases) {
    let mut d = stage(dir);
    let scope = d.w().kept_scope(ITEM);
    let p = d.w().within(scope, |w| Panel::new(w, ITEM));
    d.w().add_item(ITEM, "Configuration", p.builder());
    let button = "Prepare configuration action";
    attach(&mut d, button);
    let (id, spec) = take(d.w(), model::PREFIX);
    host.complete(d.w(), id, spec).await;
    let secret = Call {
        subject: subject(d.w(), ITEM).unwrap(),
        ..desktop("space-configuration/Identity", Value::Null)
    };
    assert!(handle(d.w(), Intent::Check(secret.clone()), true).is_err());
    prepare(&mut d, button, |w| {
        p.request(
            w,
            Config::Identity {
                name: "withdraw".into(),
                address: String::new(),
            },
        )
    });
    let guard = handle(d.w(), Intent::Check(secret.clone()), true).unwrap()["guard"].clone();
    d.click(Role::Button, "Cancel preparation").unwrap();
    assert!(handle(d.w(), apply(&secret, guard), true).is_err());
    let contact = host.contact.clone();
    let private = |r| (Value::Null, Some(r));
    for (name, (args, held)) in [
        ("Refresh", (json!({}), None)),
        ("Language", (json!({"tag":"en"}), None)),
        (
            "Identity",
            private(Config::Identity {
                name: "private-fixture".into(),
                address: "desk".into(),
            }),
        ),
        ("Budget", private(Config::Budget { mib: 1024 })),
        ("Port", private(Config::Port { port: 29400 })),
        ("FindLan", private(Config::FindLan)),
        (
            "Discovery",
            private(Config::Discovery {
                enabled: [false; 4],
                minutes: 0,
                relays: String::new(),
            }),
        ),
        (
            "Contact",
            private(Config::Contact {
                uid: contact.clone(),
                trust: "known".into(),
                proximity: 2,
            }),
        ),
    ] {
        if let Some(request) = held {
            prepare(&mut d, button, |w| p.request(w, request));
        }
        let (id, spec) = check(&mut d, cases, &format!("space-configuration/{name}"), args);
        let reply = host.complete(d.w(), id, spec).await;
        let s = reply.get::<Arc<model::Snapshot>>().unwrap();
        match name {
            "Language" => assert_eq!(s.language, "en"),
            "Identity" => assert_eq!(s.name, "private-fixture"),
            "Budget" => assert_eq!(s.storage.budget, 1024 * model::MIB),
            "Port" => assert_eq!(s.port, 29400),
            "FindLan" => assert!(s.discovery[0]),
            "Discovery" => assert_eq!(s.discovery, [false; 4]),
            "Contact" => assert!(
                s.contacts
                    .iter()
                    .any(|v| v.uid == contact && v.trust == "known" && v.proximity == 2)
            ),
            "Refresh" => assert!(!s.name.is_empty()),
            _ => unreachable!(),
        }
    }
}

async fn sources(dir: &Path, host: &mut Private, cases: &mut Cases) {
    let mut d = stage(dir);
    d.w().add_item(
        ITEM,
        "Map sources",
        Rc::new(|w, _, root| map::settings(w, root)),
    );
    attach(&mut d, "Prepare map sources");
    let (id, spec) = take(d.w(), map::PREFIX);
    host.complete(d.w(), id, spec).await;
    let (id, spec) = check(&mut d, cases, "space-map/Load", json!({}));
    let loaded = host.complete(d.w(), id, spec).await;
    let revision = loaded.get::<Arc<map::Snapshot>>().unwrap().revision;
    let save = d.find(Role::Button, "Save").unwrap();
    assert!(
        control::catalog(d.w(), ITEM)
            .unwrap()
            .iter()
            .all(|entry| entry.node != save)
    );
    d.click(Role::Button, "Prepare map sources").unwrap();
    d.click(Role::Button, "Save").unwrap();
    let (id, spec) = check(&mut d, cases, "space-map/Save", Value::Null);
    let saved = host.complete(d.w(), id, spec.clone()).await;
    assert_eq!(
        saved.get::<Arc<map::Snapshot>>().unwrap().revision,
        revision + 1
    );
    assert!(
        host.send(id, spec, false).await.is_err(),
        "Stale source revision accepted"
    );
}

async fn maps(dir: &Path, host: &mut Private, cases: &mut Cases) {
    use engine::file_grants::{Mode, Origin, Scope};
    let mut d = stage(dir);
    let scope = d.w().kept_scope(ITEM);
    let p = d.w().within(scope, |w| {
        Castle::new(
            w,
            ITEM,
            castle::Saved {
                camera: Camera {
                    zoom: 5.,
                    ..Default::default()
                },
                records: vec![host.record.clone()],
                ..Default::default()
            },
            0,
            |_, _, _| vec![],
            |_| Err("no invitation".into()),
        )
    });
    d.w().add_item(ITEM, "Trial map", p.builder());
    let button = "Prepare map action";
    attach(&mut d, button);
    d.w().store.out.clear();
    for name in ["Paint", "Feed"] {
        let (id, spec) = check(&mut d, cases, &format!("space-view/{name}"), json!({}));
        let data = host.send(id, spec, true).await.unwrap().unwrap();
        if name == "Paint" {
            let castle::Answer::Picture(picture) = data.get::<castle::Answer>().unwrap() else {
                panic!("wrong frame")
            };
            assert!(picture.rgba_bytes > 0);
        } else {
            assert!(data.get::<Arc<map::feed::Page>>().is_some());
        }
    }
    let point = Coordinate {
        latitude: 0.1,
        longitude: 0.5,
    };
    let wrong = Call {
        subject: subject(d.w(), ITEM).unwrap(),
        ..desktop(
            "space-view/SavePoint",
            json!({"record":nucleus::new_uid("r"),"point":point}),
        )
    };
    assert!(handle(d.w(), Intent::Check(wrong), true).is_err());
    let bad = Call {
        subject: subject(d.w(), ITEM).unwrap(),
        ..desktop(
            "space-navigation/Reverse",
            json!({"point":{"latitude":91,"longitude":0}}),
        )
    };
    assert!(handle(d.w(), Intent::Check(bad), true).is_err());
    let (id, spec) = check(
        &mut d,
        cases,
        "space-view/SavePoint",
        json!({"record":host.record,"point":point}),
    );
    let reply = host.complete(d.w(), id, spec).await;
    assert!(matches!(
        reply.get::<castle::Answer>(),
        Some(castle::Answer::Note(_))
    ));
    let (id, spec) = check(&mut d, cases, "space-navigation/Load", json!({}));
    let reply = host.complete(d.w(), id, spec).await;
    let navigation::Answer::Settings { revision, .. } = reply.get::<navigation::Answer>().unwrap()
    else {
        panic!()
    };
    let revision = *revision;
    prepare(&mut d, button, |w| {
        p.nav_job(
            w,
            Nav::Save {
                revision,
                geocoder: String::new(),
                router: String::new(),
                credits: "private-fixture".into(),
                online: false,
                interval: 1200,
                index: None,
                clear_index: false,
            },
            None,
        )
    });
    let (id, spec) = check(&mut d, cases, "space-navigation/Save", Value::Null);
    let reply = host.complete(d.w(), id, spec.clone()).await;
    assert!(
        matches!(reply.get::<navigation::Answer>(),Some(navigation::Answer::Settings{revision:r,..}) if *r==revision+1)
    );
    assert!(host.send(id, spec, false).await.is_err());
    let target = dir.join("private-fixture");
    std::fs::create_dir_all(&target).unwrap();
    let token = host
        .engine
        .file_grants
        .mint(
            &target,
            Mode::ReadWrite,
            Scope::Folder,
            Origin::Picked,
            false,
        )
        .unwrap();
    let definition = lince_map::region::Definition {
        dataset: "test".into(),
        source: "local".into(),
        date: "2025-01-01".into(),
        license: "owner".into(),
        credits: "fixture".into(),
        min_zoom: 3,
        max_zoom: 3,
        coverage: lince_map::Bounds::between(
            point,
            Coordinate {
                latitude: 0.2,
                longitude: 0.6,
            },
        ),
    };
    prepare(&mut d, button, |w| {
        p.nav_job(
            w,
            Nav::Region {
                definition,
                parent: format!("file:{token}"),
                name: "site".into(),
            },
            None,
        )
    });
    host.engine.file_grants.revoke(token);
    let (id, spec) = check(&mut d, cases, "space-navigation/Region", Value::Null);
    let outcome = host.send(id, spec, false).await;
    assert!(outcome.as_ref().is_err_and(|e| e.contains("grant expired")));
    assert!(!target.join("site").exists());
    respond(d.w(), id, outcome);
    // No external server is configured. Validate the actual method and
    // parameters at the provider boundary, including the offline outcome.
    for (name, args) in [
        ("Search", json!({"query":"Test plaza"})),
        ("Reverse", json!({"point":point})),
        (
            "Route",
            json!({"start":point,"end":{"latitude":0.2,"longitude":0.6},"mode":"walking"}),
        ),
    ] {
        let (id, spec) = check(&mut d, cases, &format!("space-navigation/{name}"), args);
        let outcome = host.send(id, spec, false).await;
        assert!(outcome.is_err(), "Offline map unexpectedly used a provider");
        respond(d.w(), id, outcome);
    }
    d.click(Role::Button, button).unwrap();
    d.click(Role::Button, "Locate me").unwrap();
    let (id, spec) = check(&mut d, cases, "space-view/Locate", Value::Null);
    let outcome = host.send(id, spec, false).await;
    assert!(outcome.as_ref().is_err_and(|e| e.contains("practice Cell")));
    respond(d.w(), id, outcome);
    d.click(Role::Button, "Draw area").unwrap();
    let view=d.find(Role::Button,"Map. Drag or use arrow keys to pan. Plus and minus zoom. D draws an area. Enter picks a point. Escape clears.").unwrap();
    // Use the mounted viewport's keyboard path. A raw pointer press in
    // StageDouble does not synthesize the compositor's value gesture.
    d.w().set_focus(Some(view));
    d.pump();
    for key in [0xff0d, 0xff53, 0xff54, 0xff0d] {
        d.press(key);
    }
    // Panning itself refreshes the visible map. Inspect those requests
    // before arming the download so the empty-outbox assertion below
    // checks the review alone. Neither refresh may write or use location.
    for event in d.w().store.out.drain(..) {
        if let Bus::Run { spec, .. } = event
            && let Some(input) = spec.strip_prefix(castle::VIEW)
        {
            assert!(matches!(
                serde_json::from_str::<Task>(input).unwrap(),
                Task::Paint { .. } | Task::Feed(_)
            ));
        }
    }
    d.click(Role::Button, button).unwrap();
    d.click(Role::Button, "Save selected area offline").unwrap();
    let (id, spec) = check(&mut d, cases, "space-view/Download", Value::Null);
    let task: Task = serde_json::from_str(spec.strip_prefix(castle::VIEW).unwrap()).unwrap();
    assert!(matches!(task,Task::Download{area,camera} if area.valid() && camera.valid()));
    // Exercise cancellation without starting tile transfers.
    d.click(Role::Button, "Cancel download").unwrap();
    assert!(
        d.w()
            .store
            .out
            .iter()
            .any(|r| matches!(r,Bus::Stop{id:n} if *n==id))
    );
}

pub(super) async fn exercise(cases: &mut Cases) {
    let root = tempfile::tempdir().unwrap();
    let mut host = Box::pin(Private::new(root.path())).await;
    Box::pin(configuration(root.path(), &mut host, cases)).await;
    Box::pin(sources(root.path(), &mut host, cases)).await;
    Box::pin(maps(root.path(), &mut host, cases)).await;
    Box::pin(host.shared()).await;
    let schema = spaces::describe();
    for (family, members) in schema["space_arguments"].as_object().unwrap() {
        for name in members.as_object().unwrap().keys() {
            assert!(
                cases.receipts.contains_key(&(family.clone(), name.clone())),
                "Unobserved {family}/{name}"
            );
        }
    }
}

#[tokio::test]
async fn native_space_methods_require_their_live_mount_and_exact_review() {
    let mut cases = Cases::default();
    Box::pin(exercise(&mut cases)).await;
    assert_eq!(cases.receipts.len(), 21);
}
