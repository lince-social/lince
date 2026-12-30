pub(crate) mod area;
pub(crate) mod canvas;
pub(crate) mod control;
pub(crate) mod design;
mod display;
mod document;
mod features;
mod files;
pub(crate) mod insight;
pub(crate) mod events;
pub mod media;
mod media_controls;
mod lynx;
mod motion;
mod presentation;
pub(crate) mod preferences;
mod sync;
mod voice;
mod spaces;
pub(crate) mod simulation;
mod workspace;
#[cfg(test)]
mod coverage_tests;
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
    _lynx: Lease,
    files: files::Service,
    insight: insight::Service,
    poster: Poster,
    capacity: tokio::sync::Semaphore,
    releases: Arc<tokio::sync::Semaphore>,
    session: bool,
}

pub(crate) fn attach(
    engine: &Arc<engine::Engine>,
    poster: Poster,
    session: bool,
) -> Result<Lease, String> {
    let lease = engine.behaviors.attach(
        "desktop".into(),
        Arc::new(Desktop {
            _lynx: lynx::attach(&engine.behaviors, poster.clone())?,
            files: files::Service::new(engine.file_grants.clone()),
            insight: insight::Service::new(Arc::downgrade(engine)),
            poster: poster.clone(),
            capacity: tokio::sync::Semaphore::new(32),
            releases: Arc::new(tokio::sync::Semaphore::new(8)),
            session,
        }),
    )?;
    let emitter = lease.emitter();
    poster.post(move |w| {
        crate::theme::live::release(w, None);
        events::attach(w, emitter);
    });
    Ok(lease)
}

pub(crate) fn install(w: &mut World) {
    media::install(w);
    sync::install(w);
    voice::install(w);
    spaces::install(w);
    w.set_ext(Rc::new(presentation::Windows::default()));
    w.set_ext(Rc::new(control::Names::default()));
    w.set_ext(Rc::new(lince_content::NativeEvents(events::gesture)));
    w.set_ext(Rc::new(lince_life::karma::BehaviorEditor(panel::karma)));
    w.set_ext(Rc::new(lince_workspace::item::properties::Behaviors(
        panel::selection,
    )));
}

#[async_trait::async_trait]
impl Owner for Desktop {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String> {
        if engine::operation_origin::is_delegated()
            && matches!(&intent, Intent::Read(call) | Intent::Check(call) | Intent::Apply { call, .. }
                if call.member.starts_with("sync-workspace/") || call.member == "sync-request/Workspace")
        {
            return Err("Workspace sharing requires a verified participant on this host.".into());
        }
        if actor.is_some() || (engine::operation_origin::is_fiote()
            && !matches!(&intent, Intent::Describe(_))) {
            return Err("This presentation belongs to the local operator".into());
        }
        if files::handles(&intent) {
            return self.files.run(&self.poster, intent).await;
        }
        if insight::background(&intent) {
            return self.insight.run(intent).await;
        }
        let release = matches!(&intent, Intent::Release(_));
        let (_permit, cancellation) = if release {
            let reserved = tokio::time::timeout(Duration::from_secs(5), self.releases.clone().acquire_owned())
                .await.map_err(|_| "Desktop cancellation backlog")?
                .map_err(|_| "Desktop closed")?;
            (None, Some(reserved))
        } else {
            (Some(self.capacity.try_acquire().map_err(|_| "Content is busy")?), None)
        };
        if workspace::lifecycle::handles(&intent) {
            return tokio::time::timeout(
                Duration::from_secs(5),
                workspace::lifecycle::dispatch(&self.poster, self.session, intent),
            )
            .await
            .map_err(|_| "Workspace action expired")?;
        }
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let session = self.session;
        let press = engine::geist::current_press();
        self.poster.post(move |w| {
            let _reserved = cancellation;
            if sender.is_closed() && !release {
                return;
            }
            if document::is_component(&intent) {
                document::dispatch_component(w,intent,sender);
            } else if display::handles(&intent) {
                display::dispatch(w, intent, session, sender);
            } else if features::handles(&intent) {
                features::dispatch(w, intent, sender);
            } else if crate::driver::bench_castle::owner::handles(&intent) {
                if let Intent::Release(binding) = &intent {
                    crate::theme::live::release(w, Some(binding));
                    media::release(w, binding);
                    sync::release(w, binding);
                    voice::release(w, binding);
                    simulation::release(w, binding);
                }
                crate::driver::bench_castle::owner::dispatch(w, intent, sender,press.as_deref());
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
        Intent::Read(call) if call.member.starts_with("insight-panel/") =>
            insight::read(w,&call,session),
        Intent::Read(call) => match call.member.as_str() {
            "control" => control::read(w, &call),
            "appearance" => crate::theme::inspect::read(w, &call),
            "organ" | "castle" => features::read(w, &call),
            "event" => events::read(w, &call),
            "area-event" => area::read(w, &call),
            "media" => media::read(w, &call),
            "component" | "document" => document::read(w, &call),
            "workspace" => workspace::read(w),
            "window" => presentation::inspect(w, &call.subject),
            "item" => workspace::inspect(w, item(w, &call.subject)?),
            _ => Err("Choose a workspace, item or control reading".into()),
        },
        Intent::Check(call) => route(w, call, session, None),
        Intent::Apply {
            call,
            expires_at_ms,
            ticket,
            guard,
            binding,
        } => {
            if nucleus::execution::now().timestamp_millis() >= expires_at_ms {
                return Err("Stale control".into());
            }
            let checked = route(w, call.clone(), session, None)?;
            if checked["guard"] != guard {
                return Err("The live target changed".into());
            }
            if media_controls::handles(&call.member) {
                media_controls::consume(w,&checked,&binding,&ticket)?;
            }
            let outcome = if crate::theme::live::handles(&call.member) {
                crate::theme::live::apply(w, &call, &binding, &ticket, expires_at_ms)?
            } else {
                route(w, call, session, Some(binding))?
            };
            Ok(json!({"ticket":ticket,"owner":"desktop","outcome":outcome}))
        }
        Intent::Release(binding) => Ok(json!({"holds":0,"released_media":media::release(w, &binding),
            "released_paint":crate::theme::live::release(w, Some(&binding)),
            "released_sync":sync::release(w,&binding),
            "released_voice":voice::release(w,&binding),
            "released_simulation":simulation::release(w,&binding)})),
    }
}

fn route(w: &mut World, call: Call, session: bool, binding: Option<nucleus::geist::Revision>) -> Result<Value, String> {
    let apply = binding.is_some();
    if call.version != 1 {
        return Err("Unsupported desktop operation revision".into());
    }
    if w.pressed.is_some() {
        return Err("Manual input has priority".into());
    }
    if crate::theme::live::handles(&call.member) {
        crate::theme::live::check(w, &call)
    } else if insight::handles(&call.member) {
        insight::invoke(w,&call,session,apply)
    } else if call.member.starts_with("fiote-voice/") {
        voice::invoke(w,&call,session,binding)
    } else if call.member.starts_with("organ/") || call.member.starts_with("castle/")
        || call.member.starts_with("transfer-simulation/") {
        features::invoke(w, &call, apply)
    } else if crate::driver::geist::owner::handles(&call.member) {
        let placement = item(w, &call.subject)?;
        crate::driver::geist::owner::invoke(w, placement, &call, apply)
    } else if call.member.starts_with("presentation/") {
        presentation::invoke(w, &call, apply)
    } else if call.member.starts_with("media/") {
        media::invoke(w, &call, binding)
    } else if media_controls::handles(&call.member) {
        media_controls::invoke(w,&call,session,apply)
    } else if preferences::handles(&call.member) {
        preferences::invoke(w,&call,session,apply)
    } else if call.member.starts_with("area-drawing/") {
        canvas::draw(w,&call,apply)
    } else if call.member.starts_with("simulation-native/") || call.member.starts_with("simulation-command/") {
        simulation::invoke(w,&call,binding)
    } else if call.member.starts_with("space-") {
        spaces::invoke(w,&call,apply)
    } else if call.member.starts_with("sync-") {
        sync::invoke(w,&call,session,binding)
    } else if call.member.starts_with("document/") {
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
    fn inspection_tracks_scroll_clipping_and_resolved_styles_without_changing_identity() {
        use lince_content::{
            rows::NodeKind,
            style::{LayoutStyle, Visual},
        };
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [640., 480.]);
        install(stage.w());
        stage.w().add_item(
            1,
            "Viewport",
            Rc::new(|w, _, root| {
                let panel = w.node(
                    root,
                    NodeKind::Scroll,
                    LayoutStyle::column().fixed(120., 40.).scroll_y(),
                    Visual::NONE,
                );
                let button = look::button(w, panel, "Inspect", |_| {});
                w.part_key(button, "inspect");
                w.set_layout(button, LayoutStyle::row().fixed(120., 80.).gap(7.));
            }),
        );
        stage.place(1, [20., 30.], [320., 240.], Lod::Live);
        stage.pump();
        stage.attach();
        stage.pump();
        let inspect = |w: &World| {
            control::list(w, 1)
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == "Inspect")
                .unwrap()
                .clone()
        };
        let w = stage.w();
        let before = inspect(w);
        assert_eq!(before["bounds"], json!([0., 0., 120., 80.]));
        assert_eq!(before["clipped_bounds"], json!([0., 0., 120., 40.]));
        assert_eq!(before["style"]["gap"], json!([7., 7.]));
        let node = control::catalog(w, 1)
            .unwrap()
            .into_iter()
            .find(|p| json!(p.path) == before["part"])
            .unwrap()
            .node;
        let (_, slot, _) = w.region_of(node).unwrap();
        stage.send(lince_wire::UiEvent::Scroll {
            item: 1,
            slot,
            offset: [5., 21.],
        });
        stage.pump();
        let after = inspect(stage.w());
        assert_eq!(before["generation"], after["generation"]);
        assert_eq!(before["canvas_part"], after["canvas_part"]);
        assert_eq!(after["bounds"], json!([-5., -21., 120., 80.]));
        assert_eq!(after["clipped_bounds"], json!([0., 0., 115., 40.]));
    }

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
                look::button(w, approve, "Hidden approval child", |_| {});
                let secret = look::button(w, root, "Private field", |_| {});
                w.rows.semantics.get_mut(&secret).unwrap().secret = true;
                look::button(w, secret, "Sensitive child", |_| {});
            }),
        );
        stage.place(1, [0., 0.], [450., 340.], Lod::Live);
        stage.attach();
        let w = stage.w();
        let uid = subject(w, 1).unwrap();
        let rows = control::list(w, 1).unwrap();
        for label in [
            "Approval",
            "Hidden approval child",
            "Private field",
            "Sensitive child",
        ] {
            assert!(!rows.to_string().contains(label));
        }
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
        let before = control::read(w, &call).unwrap();
        assert!(before["canvas_part"].is_string());
        assert!(before["generation"].is_string());
        let node = control::resolve(w, &call).unwrap().node;
        w.rows.lbox[node as usize].x += 4.;
        let moved = control::read(w, &call).unwrap();
        assert_ne!(moved["bounds"], before["bounds"]);
        assert_eq!(moved["generation"], before["generation"]);
        assert!(handle(w, apply(call.clone(), check["guard"].clone()), false).is_err());
        let check = handle(w, Intent::Check(call.clone()), false).unwrap();
        w.release_item(1);
        w.build_item(1);
        assert!(handle(w, apply(call.clone(), check["guard"].clone()), false).is_err());
        assert_ne!(
            control::read(w, &call).unwrap()["generation"],
            before["generation"]
        );
        let part = control::resolve(w, &call).unwrap();
        w.rows.semantics.get_mut(&part.node).unwrap().disabled = true;
        assert!(handle(w, Intent::Check(call), false).is_err());
        assert_eq!(count.get(), 6);
    }
}
