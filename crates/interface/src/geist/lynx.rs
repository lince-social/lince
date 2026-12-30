use super::*;

struct Habitat {
    poster: Poster,
    capacity: tokio::sync::Semaphore,
}

pub(super) fn attach(engine: &engine::Engine, poster: Poster) -> Result<Lease, String> {
    engine.behaviors.attach(
        "lynx".into(),
        Arc::new(Habitat {
            poster,
            capacity: tokio::sync::Semaphore::new(32),
        }),
    )
}

#[async_trait::async_trait]
impl Owner for Habitat {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String> {
        if actor.is_some() {
            return Err("Lynxes belong to the local session".into());
        }
        if matches!(intent, Intent::Describe(_)) {
            return Ok(crate::lynx::describe());
        }
        if matches!(intent, Intent::Release(_)) {
            return Ok(json!({"holds":0}));
        }
        let _permit = self
            .capacity
            .try_acquire()
            .map_err(|_| "Lynx controls busy")?;
        let fiote = engine::operation_origin::is_fiote();
        let (send, rx) = tokio::sync::oneshot::channel();
        self.poster.post(move |w| {
            if !send.is_closed() {
                let _ = send.send(dispatch(w, intent, fiote));
            }
        });
        tokio::time::timeout(Duration::from_secs(4), rx)
            .await
            .map_err(|_| "Lynx control expired")?
            .map_err(|_| "Lynx closed")?
    }
}

fn state(w: &World, id: ItemId, fiote: bool) -> Result<Value, String> {
    let state = crate::lynx::inspect(w, id).ok_or("Choose a live Lynx placement")?;
    if fiote && state["rules"]["mode"] != "directed" {
        return Err("The operator must choose Directed for this lynx".into());
    }
    Ok(state)
}

fn resolve(w: &World, call: &Call, fiote: bool) -> Result<(ItemId, Value), String> {
    if call.owner != "lynx" || !call.part.is_empty() || call.version != 1 {
        return Err("Address a Lynx placement without a part".into());
    }
    let id = item(w, &call.subject)?;
    Ok((id, state(w, id, fiote)?))
}

fn dispatch(w: &mut World, intent: Intent, fiote: bool) -> Result<Value, String> {
    let (call, approval) =
        match intent {
            Intent::Discover(query) => {
                if !query.is_null()
                    && query
                        .as_object()
                        .is_none_or(|a| a.keys().any(|k| k != "subject"))
                {
                    return Err("Discover all lynxes or choose a subject".into());
                }
                let ids = if let Some(uid) = query.get("subject") {
                    vec![item(w, uid.as_str().ok_or("Use a placement UID")?)?]
                } else {
                    crate::lynx::ids(w)
                };
                let lynxes=ids.into_iter().filter_map(|id|{
                let value=state(w,id,fiote).ok()?;
                let uid=subject(w,id)?;
                Some(json!({"uid":uid,"mode":value["rules"]["mode"],"motion":value["motion"]}))
            }).collect::<Vec<_>>();
                return Ok(json!({"lynxes":lynxes}));
            }
            Intent::Read(call) if call.member == "state" && call.args.is_null() => {
                return resolve(w, &call, fiote).map(|(_, value)| value);
            }
            Intent::Check(call) => (call, None),
            Intent::Apply {
                call,
                expires_at_ms,
                ticket,
                guard,
                ..
            } => {
                if nucleus::execution::now().timestamp_millis() >= expires_at_ms {
                    return Err("Expired lynx request".into());
                }
                (call, Some((ticket, guard)))
            }
            _ => return Err("Read state, configure behavior or send an action".into()),
        };
    if w.pressed.is_some() {
        return Err("Manual input has priority".into());
    }
    if fiote && call.member != "act" {
        return Err("Only the operator can set lynx rules".into());
    }
    let (id, previous) = resolve(w, &call, fiote)?;
    let (change, identity, revision) = crate::lynx::review(w, id, &call.member, &call.args)?;
    let guard =
        nucleus::json::sha256_hex(&(&call, identity, revision)).map_err(|e| e.to_string())?;
    let Some((ticket, checked)) = approval else {
        let review = call.member == "configure" || previous["rules"]["mode"] != "directed";
        return Ok(json!({"guard":guard,"review":review,"revision":revision}));
    };
    if checked != guard {
        return Err("The lynx or its instructions changed".into());
    }
    crate::lynx::apply(w, id, change)?;
    Ok(
        json!({"ticket":ticket,"owner":"lynx","outcome":{"accepted":true,"state":crate::lynx::inspect(w,id)}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        vocab::Lod,
    };
    use std::time::Instant;

    fn mounted() -> (StageDouble, String) {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [900., 720.]);
        let pid = Pid::generate();
        crate::lynx::declare(stage.w(), 7, "Lynx", &[], pid);
        crate::areas::placed(stage.w(), 7, pid);
        stage.place(7, [10., 10.], [590., 590.], Lod::Live);
        stage.attach();
        stage.pump();
        (stage, pid.ulid())
    }

    fn check(w: &mut World, uid: &str, op: &str, args: Value, fiote: bool) -> (Value, Intent) {
        let call = Call {
            owner: "lynx".into(),
            member: op.into(),
            version: 1,
            subject: uid.into(),
            part: vec![],
            args,
        };
        let offer = dispatch(w, Intent::Check(call.clone()), fiote).unwrap();
        let intent = Intent::Apply {
            call,
            guard: offer["guard"].clone(),
            binding: nucleus::geist::Revision {
                uid: "test".into(),
                revision: 1,
            },
            ticket: "visit".into(),
            expires_at_ms: i64::MAX,
        };
        (offer, intent)
    }

    #[test]
    fn only_directed_lynxes_accept_fiotes_and_prior_previews_expire() {
        let (mut stage, uid) = mounted();
        let w = stage.w();
        let list = || Intent::Discover(Value::Null);
        assert_eq!(dispatch(w, list(), true).unwrap()["lynxes"], json!([]));
        assert_eq!(dispatch(w, list(), false).unwrap()["lynxes"][0]["uid"], uid);
        let (offer, enable) = check(w, &uid, "configure", json!({"mode":"directed"}), false);
        assert_eq!(offer["review"], true);
        assert!(dispatch(w, enable.clone(), true).is_err());
        dispatch(w, enable, false).unwrap();
        assert_eq!(dispatch(w, list(), true).unwrap()["lynxes"][0]["uid"], uid);
        let (offer, change) = check(w, &uid, "act", json!({"action":"lie"}), true);
        assert_eq!(offer["review"], false);
        let accepted = dispatch(w, change.clone(), true).unwrap();
        assert_eq!(accepted["outcome"]["state"]["motion"], "lying_down");
        assert!(dispatch(w, change, true).is_err());
        let (_, queued) = check(w, &uid, "act", json!({"action":"sit"}), true);
        let (_, stop) = check(
            w,
            &uid,
            "configure",
            json!({"mode":"static","pose":"sit"}),
            false,
        );
        dispatch(w, stop, false).unwrap();
        assert!(dispatch(w, queued, true).is_err());
        assert_eq!(crate::lynx::inspect(w, 7).unwrap()["motion"], "sitting");
    }

    #[test]
    fn a_lynx_binding_accepts_an_approved_fiote_and_keeps_the_workspace_private() {
        let (mut stage, uid) = mounted();
        let (_, enable) = check(
            stage.w(),
            &uid,
            "configure",
            json!({"mode":"directed"}),
            false,
        );
        dispatch(stage.w(), enable, false).unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_stack_size(16 << 20)
            .enable_all()
            .build()
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let engine = Arc::new(rt.block_on(engine::Engine::open_memory()).unwrap());
        rt.block_on(async {
            cell::geist::install(&engine, "private".into(), root.path().to_owned()).unwrap()
        });
        let _lease = super::super::attach(&engine, stage.w().poster(), false).unwrap();
        let test=rt.spawn(async move{
            let ask=|v|engine.geist(None,serde_json::from_value(v).unwrap());
            let mut draft=crate::lynx::describe()["fiote_binding"].clone();
            draft["fiotes"]=json!(["guest"]);
            draft["reads"]["body"]["subject"]=json!(uid);
            for action in draft["actions"].as_array_mut().unwrap() {
                action["call"]["subject"]=json!(uid);
            }
            let saved=ask(json!({"do":"install","draft":draft})).await.unwrap();
            let binding=&saved["binding"];
            ask(json!({"do":"change","binding":binding,"change":"enable"})).await.unwrap();
            let attempt=|ticket:&str|ask(json!({"do":"invoke","binding":binding,"ticket":ticket,"event":{"action":"sit"}}));
            assert!(engine::operation_origin::fiote("other","other-thread",attempt("no")).await.is_err());
            engine::operation_origin::fiote("guest","thread",async{
                let hidden=ask(json!({"do":"read","call":{"owner":"desktop","member":"item","version":1,"subject":uid}})).await;
                assert!(hidden.is_err());
                let before=ask(json!({"do":"read","call":{"owner":"lynx","member":"state","version":1,"subject":uid}})).await.unwrap();
                assert_eq!(before["motion"],"standing");
                let result=attempt("approved").await.unwrap();
                let after=ask(json!({"do":"read","call":{"owner":"lynx","member":"state","version":1,"subject":uid}})).await.unwrap();
                assert_eq!(after["motion"],"sitting_down","{result}");
            }).await;
        });
        let start = Instant::now();
        while !test.is_finished() {
            stage.pump();
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(2));
        }
        rt.block_on(test).unwrap();
    }
}
