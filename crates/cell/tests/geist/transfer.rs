//! New owners supplied after the provider is registered. Only the operator
//! supplies a mapping between their contracts. No model knows an owner name.
use super::*;
use engine::geist::{Intent, Owner};
use nucleus::geist::Call;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
struct Ruler {
    centimetres: AtomicBool,
}

#[async_trait::async_trait]
impl Owner for Ruler {
    async fn handle(&self, actor: Option<&str>, req: Intent) -> Result<Value, String> {
        assert!(actor.is_none());
        let unit = if self.centimetres.load(Ordering::Acquire) {
            "cm"
        } else {
            "mm"
        };
        match req {
            Intent::Describe(_) => Ok(json!({"version":1,"members":["length"],"unit":unit})),
            Intent::Discover(_) => Ok(json!({"subjects":["sample"]})),
            Intent::Read(c)
                if c.member == "length"
                    && c.subject == "sample"
                    && c.version == 1
                    && c.args["unit"] == unit =>
            {
                Ok(json!({"value":7,"unit":unit}))
            }
            Intent::Release(_) => Ok(Value::Null),
            _ => Err("Read only. Check the selected unit and revision".into()),
        }
    }
}

struct Guide {
    version: AtomicU32,
    position: AtomicU32,
}

impl Guide {
    fn check(&self, c: &Call) -> Result<u32, String> {
        let offset = &c.args["offset"];
        if c.member != "align"
            || c.version != self.version.load(Ordering::Acquire)
            || offset["unit"] != "mm"
        {
            return Err("Refresh the guide contract".into());
        }
        offset["value"]
            .as_u64()
            .filter(|n| *n <= 9)
            .map(|n| n as u32)
            .ok_or("Out of range".into())
    }
}

#[async_trait::async_trait]
impl Owner for Guide {
    async fn handle(&self, actor: Option<&str>, req: Intent) -> Result<Value, String> {
        assert!(actor.is_none());
        let before = self.position.load(Ordering::Acquire);
        match req {
            Intent::Describe(_) => Ok(
                json!({"version":self.version.load(Ordering::Acquire),"members":["align"],"unit":"mm"}),
            ),
            Intent::Discover(_) => Ok(json!({"subjects":[""]})),
            Intent::Check(c) => {
                self.check(&c)?;
                Ok(json!({"guard":before,"review":true}))
            }
            Intent::Apply { call, guard, .. } if guard == before => {
                let x = self.check(&call)?;
                self.position
                    .compare_exchange(before, x, Ordering::AcqRel, Ordering::Acquire)
                    .map_err(|_| "stale guide")?;
                Ok(json!(x))
            }
            Intent::Release(_) => Ok(Value::Null),
            _ => Err("Select a current guide".into()),
        }
    }
}

#[derive(Default)]
struct Indicator(AtomicU32);

#[async_trait::async_trait]
impl Owner for Indicator {
    async fn handle(&self, actor: Option<&str>, req: Intent) -> Result<Value, String> {
        assert!(actor.is_none());
        let valid = |c: &Call| c.member == "blink" && c.args.is_null() && c.version == 1;
        let count = self.0.load(Ordering::Acquire);
        match req {
            Intent::Describe(_) => Ok(json!({"version":1,"members":["blink"]})),
            Intent::Discover(_) => Ok(json!({"subjects":[""]})),
            Intent::Check(c) if valid(&c) => Ok(json!({"guard":count,"review":false})),
            Intent::Apply { call, guard, .. } if valid(&call) && guard == count => {
                self.0
                    .compare_exchange(count, count + 1, Ordering::AcqRel, Ordering::Acquire)
                    .map_err(|_| "stale indicator")?;
                Ok(json!(count + 1))
            }
            Intent::Release(_) => Ok(Value::Null),
            _ => Err("Blink accepts no payload".into()),
        }
    }
}

fn draft(rule: &str, remote: bool) -> Value {
    let domain = json!({"object":{"value":{"integer":{"min":0,"max":9}},"unit":{"choice":["mm"]}}});
    let runtime = if remote {
        json!({"structured":{"provider":"drafting","inputs":{"sample":{"read":"/reads/meter"}},
            "outputs":{"point":domain,"signal":"boolean"}}})
    } else {
        json!("rule")
    };
    let point = if remote {
        "/model/point"
    } else {
        "/reads/meter"
    };
    let blink = if remote {
        json!({"read":"/model/signal"})
    } else {
        json!({"literal":true})
    };
    json!({"name":"Mark a length","budget_ms":30000,"runtime":runtime,"karma":[rule],
    "reads":{"meter":{"owner":"ruler","version":1,"member":"length","subject":"sample","args":{"unit":"mm"}}},
    "actions":[
        {"call":{"owner":"guide","version":1,"member":"align","args":{"offset":{"value":0,"unit":"mm"}}},
         "slots":{"/offset":{"domain":domain,"value":{"read":point}}}},
        {"call":{"owner":"indicator","version":1,"member":"blink"},"when":blink}
    ]})
}

async fn trigger(engine: &Engine, remote: bool, slug: &str) -> (Value, String) {
    let input = record(engine, slug).await;
    let source = format!("@{slug}");
    let rule = save(engine, None, &source, "@marker = 0").await;
    let binding = enable(engine, draft(&rule, remote)).await;
    let activation = json!({"uid":binding["uid"],"revision":binding["revision"],
        "operation":"decide","review":true,"budget_ms":30000});
    save(
        engine,
        Some(&rule),
        &source,
        &format!("@marker: geist({activation})"),
    )
    .await;
    engine.append_user(&input, 2.).await.unwrap();
    (binding, outcome(engine).await)
}

#[tokio::test]
async fn a_headless_rule_transfers_a_structured_provider_to_independent_new_owners() {
    let (engine, root) = host().await;
    record(&engine, "marker").await;
    let socket = root.path().join("measure");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let provider = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let length = stream.read_u32().await.unwrap() as usize;
            assert!(length < 8192);
            let mut bytes = vec![0; length];
            stream.read_exact(&mut bytes).await.unwrap();
            let req: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(req["inputs"], json!({"sample":{"value":7,"unit":"mm"}}));
            let reply = serde_json::to_vec(&json!({"nonce":req["nonce"],"version":1,
                "outputs":{"point":req["inputs"]["sample"],"signal":true}}))
            .unwrap();
            stream.write_u32(reply.len() as u32).await.unwrap();
            stream.write_all(&reply).await.unwrap();
        }
    });
    request(
        &engine,
        json!({"do":"provider","name":"drafting","socket":socket}),
    )
    .await
    .unwrap();
    let ruler = Arc::new(Ruler::default());
    let guide = Arc::new(Guide {
        version: AtomicU32::new(1),
        position: AtomicU32::new(0),
    });
    let indicator = Arc::new(Indicator::default());
    let _ruler = engine
        .behaviors
        .attach("ruler".into(), ruler.clone())
        .unwrap();
    let _guide = engine
        .behaviors
        .attach("guide".into(), guide.clone())
        .unwrap();
    let _indicator = engine
        .behaviors
        .attach("indicator".into(), indicator.clone())
        .unwrap();
    let current = || {
        (
            guide.position.load(Ordering::Acquire),
            indicator.0.load(Ordering::Acquire),
        )
    };
    let review = |binding: &Value, ticket: &str| json!({"do":"review","binding":binding,"ticket":ticket,"accept":true});
    let invoke =
        |binding: &Value, ticket: &str| json!({"do":"invoke","binding":binding,"ticket":ticket});
    let (remote, ticket) = trigger(&engine, true, "external").await;
    assert_eq!(current(), (0, 0));
    let accepted = request(&engine, review(&remote, &ticket)).await.unwrap();
    assert_eq!(accepted["status"], "committed");
    assert_eq!(current(), (7, 1));
    assert!(request(&engine, review(&remote, &ticket)).await.is_err());
    assert_eq!(
        request(&engine, invoke(&remote, "old-unit")).await.unwrap()["status"],
        "proposed"
    );
    provider.await.unwrap();
    ruler.centimetres.store(true, Ordering::Release);
    assert!(request(&engine, review(&remote, "old-unit")).await.is_err());
    assert_eq!(current(), (7, 1));
    ruler.centimetres.store(false, Ordering::Release);
    request(
        &engine,
        json!({"do":"provider","name":"drafting","socket":null}),
    )
    .await
    .unwrap();
    assert!(
        request(&engine, invoke(&remote, "unplugged"))
            .await
            .is_err()
    );
    let replay = request(
        &engine,
        json!({"do":"replay","binding":remote,"ticket":ticket}),
    )
    .await
    .unwrap();
    assert_eq!(replay["matches"], true);
    assert_eq!(replay["external_calls"], 0);

    let (local, ticket) = trigger(&engine, false, "internal").await;
    assert_eq!(current(), (7, 1));
    let repeated = request(&engine, review(&local, &ticket)).await.unwrap();
    assert_eq!(
        accepted["decision"]["actions"],
        repeated["decision"]["actions"]
    );
    assert_eq!(current(), (7, 2));
    guide.version.store(2, Ordering::Release);
    assert!(
        request(&engine, invoke(&local, "old-schema"))
            .await
            .is_err()
    );
    assert_eq!(current(), (7, 2));
    assert!(engine.run_due_effects().await.unwrap().is_empty());
}
