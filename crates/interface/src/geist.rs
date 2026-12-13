//! A control lives on Content. Only a typed request and a bounded reply
//! cross the mailbox. Re-resolve the placement and part on every call.
mod control;
pub(crate) mod design;
mod document;
mod presentation;
mod workspace;
pub(crate) use presentation::windows_changed;
mod panel;
use engine::geist::{Intent, Lease, Owner};
use lince_content::{jobs::Poster, reactive::RtExt, rows::NodeIdx, vocab::ItemId, world::World};
use lince_scene::Pid;
use nucleus::geist::Call;
pub(crate) use panel::composer;
use serde_json::{Value, json};
use std::{rc::Rc, sync::Arc, time::Duration};

struct Desktop {
    poster: Poster,
    capacity: tokio::sync::Semaphore,
    session: bool,
}

pub(crate) fn attach(
    engine: &engine::Engine,
    poster: Poster,
    session: bool,
) -> Result<Lease, String> {
    engine.behaviors.attach(
        "desktop".into(),
        Arc::new(Desktop {
            poster,
            capacity: tokio::sync::Semaphore::new(32),
            session,
        }),
    )
}

pub(crate) fn install(w: &mut World) {
    w.set_ext(Rc::new(presentation::Windows::default()));
    w.set_ext(Rc::new(control::Names::default()));
    w.set_ext(Rc::new(lince_workspace::item::properties::Behaviors(
        panel::selection,
    )));
}

#[async_trait::async_trait]
impl Owner for Desktop {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String> {
        if actor.is_some() {
            return Err("This presentation belongs to the local operator".into());
        }
        let _permit = self.capacity.try_acquire().map_err(|_| "Content is busy")?;
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let session = self.session;
        self.poster.post(move |w| {
            if sender.is_closed() {
                return;
            }
            if crate::driver::bench_castle::owner::handles(&intent) {
                crate::driver::bench_castle::owner::dispatch(w, intent, sender);
            } else {
                let _ = sender.send(handle(w, intent, session));
            }
        });
        tokio::time::timeout(Duration::from_secs(5), receiver)
            .await
            .map_err(|_| "Content response expired")?
            .map_err(|_| "Content closed")?
    }
}

fn item(w: &World, subject: &str) -> Result<ItemId, String> {
    if let Some(key) = subject.strip_prefix("live/").and_then(Pid::from_ulid) {
        return w
            .items
            .iter()
            .find_map(|(id, it)| {
                (!w.is_inert(*id) && it.live_identity.get() == Some(&key.0)).then_some(*id)
            })
            .ok_or("The presentation was replaced".into());
    }
    let pid = Pid::from_ulid(subject).ok_or("Choose a placement UID")?;
    let placed = w
        .ext::<crate::areas::Placed>()
        .ok_or("No placement registry")?;
    let id = placed.item_of(pid).ok_or("Placement was removed")?;
    if placed.pid_of(id) != Some(pid) || w.is_inert(id) || !w.items.contains_key(&id) {
        return Err("Placement changed or is only a preview".into());
    }
    Ok(id)
}

fn subject(w: &World, id: ItemId) -> Option<String> {
    if let Some(pid) = w.ext::<crate::areas::Placed>().and_then(|p| p.pid_of(id)) {
        return Some(pid.ulid());
    }
    let key = w
        .items
        .get(&id)?
        .live_identity
        .get_or_init(|| Pid::generate().0);
    Some(format!("live/{}", Pid(*key).ulid()))
}

fn handle(w: &mut World, intent: Intent, session: bool) -> Result<Value, String> {
    match intent {
        Intent::Describe(member) => workspace::describe(member.as_deref(), session),
        Intent::Discover(query) => workspace::discover(w, &query),
        Intent::Read(call) => match call.member.as_str() {
            "control" => control::read(w, &call),
            "component" | "document" => document::read(w, &call),
            "workspace" => workspace::read(w),
            "window" => presentation::inspect(w, &call.subject),
            "item" => workspace::inspect(w, item(w, &call.subject)?),
            _ => Err("Choose a workspace, item or control reading".into()),
        },
        Intent::Check(call) => route(w, call, session, false),
        Intent::Apply {
            call,
            expires_at_ms,
            ticket,
            guard,
            ..
        } => {
            if nucleus::execution::now().timestamp_millis() >= expires_at_ms {
                return Err("Stale control".into());
            }
            if route(w, call.clone(), session, false)?["guard"] != guard {
                return Err("The live target changed".into());
            }
            let outcome = route(w, call, session, true)?;
            Ok(json!({"ticket":ticket,"owner":"desktop","outcome":outcome}))
        }
        Intent::Release(_) => Ok(json!({"holds":0})),
    }
}

fn route(w: &mut World, call: Call, session: bool, apply: bool) -> Result<Value, String> {
    if call.version != 1 {
        return Err("Unsupported desktop operation revision".into());
    }
    if w.pressed.is_some() {
        return Err("Manual input has priority".into());
    }
    if call.member.starts_with("presentation/") {
        presentation::invoke(w, &call, apply)
    } else if call.member.starts_with("component/") || call.member.starts_with("document/") {
        document::invoke(w, &call, apply)
    } else if call.member.starts_with("workspace/")
        || call.member.starts_with("command/")
        || call.member == "select"
    {
        workspace::invoke(w, &call, session, apply)
    } else {
        control::invoke(w, &call, apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Action,
        vocab::Lod,
    };
    use lince_controls::look;
    use std::cell::Cell;

    #[test]
    fn unfamiliar_control_uses_its_native_handlers_and_rejects_a_reused_row() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1024., 768.]);
        install(stage.w());
        let count = Rc::new(Cell::new(0u32));
        let held = count.clone();
        let registered = stage
            .w()
            .register_action(Rc::new(move |_, _, args| held.set(held.get() + args[0])));
        let active = count.clone();
        stage.w().add_item(
            1,
            "Unregistered test instrument",
            Rc::new(move |w, _, root| {
                let active = active.clone();
                let direct =
                    look::button(w, root, "Increase", move |_| active.set(active.get() + 1));
                w.part_key(direct, "fine");
                let group = look::button(w, root, "Increase by five", |_| {});
                w.on_click(group, Action::Id(registered, [5, 0]));
                w.part_key(group, "coarse");
                let approve = look::button(w, root, "Approval", |_| {
                    panic!("approval must not be delegated")
                });
                w.part_key(approve, "geist-authority");
            }),
        );
        stage.place(1, [0., 0.], [450., 340.], Lod::Live);
        stage.attach();
        let w = stage.w();
        let uid = subject(w, 1).unwrap();
        let rows = control::list(w, 1).unwrap();
        assert!(!rows.to_string().contains("Approval"));
        let command = |name: &str| -> Call {
            let row = rows
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == name)
                .unwrap();
            serde_json::from_value(json!({"owner":"desktop","member":"activate","version":1,
                "subject":uid,"part":row["part"]}))
            .unwrap()
        };
        let apply = |call, guard| Intent::Apply {
            call,
            guard,
            binding: nucleus::geist::Revision {
                uid: "local".into(),
                revision: 1,
            },
            ticket: "t".into(),
            expires_at_ms: i64::MAX,
        };
        for (name, expected) in [("Increase", 1), ("Increase by five", 6)] {
            let call = command(name);
            let check = handle(w, Intent::Check(call.clone()), false).unwrap();
            assert_eq!(check["review"], true);
            handle(w, apply(call, check["guard"].clone()), false).unwrap();
            assert_eq!(count.get(), expected);
        }
        let call = command("Increase");
        let check = handle(w, Intent::Check(call.clone()), false).unwrap();
        w.release_item(1);
        w.build_item(1);
        assert!(handle(w, apply(call.clone(), check["guard"].clone()), false).is_err());
        let part = control::resolve(w, &call).unwrap();
        w.rows.semantics.get_mut(&part.node).unwrap().disabled = true;
        assert!(handle(w, Intent::Check(call), false).is_err());
        assert_eq!(count.get(), 6);
    }
}
