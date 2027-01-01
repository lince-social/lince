pub(super) mod lifecycle;
use super::*;
use crate::{
    commands,
    store::{KINDS, Placing},
};
use lince_workspace::model::{Op, Setting};

pub(super) fn model(w: &World) -> Result<Rc<lince_workspace::model::Model>, String> {
    Ok(w.ext::<Placing>()
        .ok_or("No Workspace on this client")?
        .workspace
        .model())
}

pub(super) fn describe(member: Option<&str>, session: bool) -> Result<Value, String> {
    let native = member.is_none().then(|| {
        let catalogue = crate::store::catalogue();
        json!({
            "items":catalogue.iter().map(|k| k.kind.as_ref()).collect::<Vec<&str>>(),
            "builders":crate::store::COMPONENTS.iter().map(|k| k.seeded).collect::<Vec<_>>()
        })
    });
    let commands: Vec<_> = commands::table()
        .into_iter()
        .filter(|c| member.is_none_or(|m| m == format!("command/{}", c.id)))
        .map(|c| {
            json!({"member":format!("command/{}",c.id),"name":c.name,
            "subject":if matches!(c.id.as_ref(),"edit.undo"|"edit.redo"){canvas::HISTORY}else{""},
            "scope":format!("{:?}",c.scope),"reason":commands::unavailable(&c.id,c.scope,session)})
        })
        .collect();
    let builders = crate::store::COMPONENTS
        .iter()
        .map(|family| {
            let offered = KINDS
                .iter()
                .filter(|k| (family.is_kind)(k.kind))
                .map(|k| k.kind)
                .collect::<Vec<_>>();
            json!({"seed":family.seeded,"store":offered,"events":["declare","restore","forget"]})
        })
        .collect::<Vec<_>>();
    let kinds: Vec<_> = KINDS
        .iter()
        .map(|e| json!({"kind":e.kind,"name":e.name,"size":e.size,"description":e.description,
            "create":{"owner":"desktop","member":"workspace/add-item","version":1,"args":{"kind":e.kind}},
            "parts":{"schema":"controls","resolved_by":"discover","subject":"placement UID"}}))
        .collect();
    let mut offer = features::describe();
    offer.as_object_mut().expect("feature schemas").extend(
        crate::theme::live::describe().as_object().expect("appearance schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        voice::describe().as_object().expect("Fiote voice schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        insight::describe().as_object().expect("Insight schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        simulation::describe().as_object().expect("Simulation schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        canvas::describe().as_object().expect("canvas schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        spaces::describe().as_object().expect("Space schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        sync::describe().as_object().expect("Sync schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        media_controls::describe().as_object().expect("media schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        crate::driver::geist::owner::describe().as_object().expect("studio schemas").clone()
    );
    offer.as_object_mut().expect("feature schemas").extend(
        preferences::describe().as_object().expect("desktop settings schemas").clone()
    );
    let desktop = json!({"version":1,"native":native,"items":kinds,"builders":builders,"commands":commands,"workspace":schemars::schema_for!(Op),
        "controls":control::verbs(),"presentation":presentation::describe(),"reads":["display","workspace","item","control","appearance","event","area-event","media","bench","bench/position","bench/group","component","document","window","organ","castle","placement"],
        "media":media::describe(),
        "display":display::describe(),
        "display_address":"Read display for connected head names and the current preview. Preview and Keep are separate reviewed requests. Keep and Revert take the preview identifier.",
        "files":files::describe(),
        "file_address":"Select an Explorer placement and a folder from its file_roots. Use its part and relative paths. A move can include a second root part. Every change needs review.",
        "selection":["select"],
        "events":["activated","pressed","released","cancelled","value"],
        "event_arguments":events::arguments(),
        "area_events":area::EVENTS,
        "area_source":{"member":"area-event","subject":"Area placement UID","part":["Member placement UID"],
            "args":null,"fields":area::fields(),"when":"Committed crossings only. A held drag and initial membership do not fire."},
        "document":schemars::schema_for!(lince_workspace::scene::Command),
        "component":schemars::schema_for!(lince_workspace::component::Command),
        "bench":crate::driver::bench_castle::owner::describe(),
        "control_inspection":{
            "identity":"The part path addresses the control. A new generation means the control was rebuilt. Use canvas_part for the corresponding Canvas edit when present.",
            "bounds":"Item-local logical [x, y, width, height] after scrolling. clipped_bounds intersects ancestor clips and the item viewport. Neither rectangle accounts for overlapping windows.",
            "style":"Resolved style in logical units with premultiplied RGBA colors. Text metrics describe text on this node only."
        },
        "address":"Use the placement UID as subject. For controls supply the stable part path from discovery. Workspace members use workspace/<op>. Item and workspace references are placement UIDs."});
    offer.as_object_mut().expect("feature schemas").extend(
        desktop.as_object().expect("desktop schemas").clone()
    );
    Ok(offer)
}

fn lesson_state(card: &lince_workspace::tutorial::Lesson) -> Value {
    json!({"title":card.title,"mode":card.mode,"instructions":card.instructions,
        "status":card.status,"perform":card.can_perform,"retry":card.can_retry,
        "continue":card.next_page,"closed":card.closed_summary,"practice":card.practice,
        "target":card.target.as_ref().map(|target| &target.name)})
}

fn tutorial(
    w:&World,
    model:&lince_workspace::model::Model,
    op:&lince_workspace::tutorial::TutorialOp,
)->Result<Value,String> {
    use lince_workspace::tutorial::TutorialOp as T;
    let card=w.peek(model.lesson).flatten();
    if let T::Start{page,..}=op {
        let pages=w.peek(model.lesson_pages).unwrap_or_default();
        let page=pages.iter().find(|candidate|candidate.page==*page)
            .ok_or("Choose an available lesson page")?;
        return Ok(json!([page.page,page.title,card.as_ref().map(lesson_state)]));
    }
    let card=card.ok_or("Start a lesson first")?;
    let closed=card.closed_summary.is_some();
    let available=match op {
        T::Perform=>!closed && card.can_perform,
        T::Retry=>!closed && card.can_retry,
        T::Continue=>!closed && card.next_page.is_some(),
        T::Keep|T::Discard=>closed,
        T::Mode(_)|T::Next|T::Skip|T::Close=>!closed,
        T::Start{..}=>unreachable!(),
    };
    if !available {return Err("The lesson no longer offers this action".into());}
    Ok(lesson_state(&card))
}

pub(super) fn read(w: &World) -> Result<Value, String> {
    let m = model(w)?;
    let selected = w
        .peek(m.selection)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| subject(w, id))
        .collect::<Vec<_>>();
    let pids = crate::workspace::saved_pids(w);
    let workspaces=w.peek(m.workspaces).unwrap_or_default().into_iter().map(|row|json!({
        "uid":pids.get(row.id as usize).copied().map(Pid::ulid),"name":row.name,"active":row.active})).collect::<Vec<_>>();
    let trash=w.peek(m.trash).unwrap_or_default().into_iter().map(|row|json!({
        "uid":pids.get(row.id as usize).copied().map(Pid::ulid),"name":row.name,"days_left":row.days_left})).collect::<Vec<_>>();
    Ok(
        json!({"active":crate::workspace::active(w).map(Pid::ulid),"workspaces":workspaces,"trash":trash,
        "lesson":w.peek(m.lesson).flatten().as_ref().map(lesson_state),
        "desktop_preferences":preferences::read(w),
        "selected":selected,"windows":presentation::list(w)?,"settings":m.settings_now(w),"edit":w.is_editing(w.location.workspace),"bindings":w.peek(m.bindings)}),
    )
}

pub(super) fn inspect(w: &World, id: ItemId) -> Result<Value, String> {
    let it = w.items.get(&id).ok_or("Item unavailable")?;
    let uid = subject(w, id);
    let bench = uid.as_deref().is_some_and(|uid| crate::driver::bench_castle::owner::available(w, uid));
    let simulation = simulation::discover(w, id).map(|mut state| {
        static OPERATIONS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        state["operations"] = OPERATIONS.get_or_init(|| simulation::describe()["simulation-native"].take()).clone();
        state
    });
    let kind = w.ext::<Placing>().and_then(|p| {
        p.sands
            .borrow()
            .iter()
            .find(|e| e.item == id)
            .map(|e| e.entry.kind)
    });
    Ok(
        json!({"uid":uid,"kind":kind,"title":it.title,"size":it.size,"mounted":it.is_live(),
        "paint":crate::theme::live::discover(w,id),
        "file_roots":files::discover(w,id)?,
        "media":media::available(w,id),"bench":bench,"area":area::available(w,id),
        "simulation":simulation,"lynx":crate::lynx::inspect(w,id),
        "focused":w.focus.is_some_and(|(i,_)|i==id),"controls":control::list(w,id)?}),
    )
}

pub(super) fn discover(w: &mut World, query: &Value) -> Result<Value, String> {
    if query["kind"] == "window" {
        return Ok(json!({"windows":presentation::list(w)?}));
    }
    if let Some(uid) = query.get("subject").and_then(Value::as_str) {
        if uid.starts_with("window/") {
            return presentation::inspect(w, uid);
        }
        let id = item(w, uid)?;
        if query.get("mount") == Some(&Value::Bool(true)) && !w.items[&id].is_live() {
            w.build_item(id);
        }
        return inspect(w, id);
    }
    let m = model(w)?;
    let selected = w.peek(m.selection).unwrap_or_default();
    let selected_only = query.get("selected") == Some(&Value::Bool(true));
    let first = query
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize;
    let count = query
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(128)
        .clamp(1, 512) as usize;
    let mut ids = w
        .items
        .keys()
        .copied()
        .filter(|&id| !w.is_inert(id) && (!selected_only || selected.contains(&id)))
        .filter_map(|id| Some((subject(w, id)?, id)))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    let items=ids.iter().skip(first).take(count).map(|(uid,id)|{
        let it=&w.items[id];
        json!({"uid":uid,"title":it.title,"mounted":it.is_live(),"selected":selected.contains(id)})
    }).collect::<Vec<_>>();
    let next = first.saturating_add(items.len());
    Ok(
        json!({"items":items,"next":(next<ids.len()).then_some(next),"total":ids.len(),"windows":presentation::list(w)?}),
    )
}

fn workspace(w: &World, uid: &str) -> Result<u32, String> {
    let pid = Pid::from_ulid(uid).ok_or("Choose a workspace UID")?;
    crate::workspace::saved_pids(w)
        .iter()
        .position(|x| *x == pid)
        .map(|i| i as u32)
        .ok_or("Workspace no longer available".into())
}

fn targets(w: &World, args: &Value) -> Result<Vec<ItemId>, String> {
    let uids = args.as_array().ok_or("Expected a list of placement UIDs")?;
    if uids.len() > 4096 {
        return Err("Select at most 4096 items".into());
    }
    uids.iter()
        .map(|uid| item(w, uid.as_str().ok_or("Invalid placement UID")?))
        .collect()
}

fn resolve(w: &World, call: &Call) -> Result<Op, String> {
    if let Some(command) = call.member.strip_prefix("command/") {
        if !call.args.is_null() {
            return Err("A desktop shortcut takes no arguments".into());
        }
        return Ok(Op::RunCommand(commands::path_of(command).into()));
    }
    let member = call
        .member
        .strip_prefix("workspace/")
        .ok_or("Unknown desktop operation")?;
    let mut args = call.args.clone();
    let id = || workspace(w, &call.subject);
    match member {
        "switch-workspace" | "trash-workspace" | "restore-workspace" => {
            if !args.is_null() {
                return Err("Use the workspace UID as subject without arguments".into());
            }
            args = json!(id()?);
        }
        "rename-workspace" => {
            let name = args["name"].as_str().ok_or("Choose a workspace name")?;
            if name.trim().is_empty() || name.chars().count() > 80 {
                return Err("Choose a workspace name of 1 to 80 characters".into());
            }
            args = json!({"id":id()?,"name":name.trim()});
        }
        "move-workspace" => {
            let target = args["target"].as_str().ok_or("Choose a target workspace UID")?;
            args = json!({"id":id()?,"target":workspace(w, target)?});
        }
        "open-workspace" => {
            let selected = args
                .get("item")
                .filter(|value| !value.is_null())
                .map(|s| item(w, s.as_str().ok_or("Invalid item UID")?))
                .transpose()?;
            args = json!({"workspace":id()?,"item":selected});
        }
        "set-spatial" => {
            let pid = Pid::from_ulid(&call.subject).ok_or("Invalid workspace UID")?;
            let stage = (0..=u8::MAX)
                .find(|&stage| crate::workspace::pid_of_stage(w, stage) == Some(pid))
                .ok_or("Workspace not mounted")?;
            args = json!({"workspace":stage,"spatial":args["spatial"]});
        }
        "edit-text" | "edit-component" | "remove-item" | "surface-effect" => {
            args = json!(item(w, &call.subject)?)
        }
        "delete-items" => args = json!(targets(w, &args)?),
        _ => {}
    }
    let mut payload = json!({"op":member});
    if !args.is_null() {
        payload["args"] = args;
    }
    serde_json::from_value(payload).map_err(|e| e.to_string())
}

pub(super) fn invoke(
    w: &mut World,
    call: &Call,
    session: bool,
    apply: bool,
) -> Result<Value, String> {
    let m = model(w)?;
    if w.gated() || w.has_live_modal() {
        return Err("Finish the current modal or guided interaction".into());
    }
    let active = crate::workspace::active(w).map(Pid::ulid);
    let selection = |w: &World| {
        let items = w
            .peek(m.selection)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|id| subject(w, id))
            .collect::<Vec<_>>();
        let windows = w
            .peek(m.selection_windows)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|id| presentation::uid(w, id))
            .collect::<Vec<_>>();
        json!([items, windows])
    };
    if call.member == "select" {
        let ids = targets(w, &call.args)?;
        let guard = nucleus::json::sha256_hex(&(call, active, selection(w), &ids))
            .map_err(|e| e.to_string())?;
        if apply {
            w.select(ids);
        }
        return Ok(json!({"review":false,"queued":apply,"guard":guard}));
    }
    let op = resolve(w, call)?;
    let workspace_order = || {
        crate::workspace::named(w)
            .into_iter()
            .map(|(pid, _)| pid.ulid())
            .collect::<Vec<_>>()
    };
    let incarnation = |id: &ItemId| {
        w.items.get(id).map(|it| {
            let pid = Pid(*it.live_identity.get_or_init(|| Pid::generate().0));
            (pid.ulid(), it.title.clone(), it.size)
        })
    };
    let dependency = match &op {
        Op::Set(s) => {
            if !s.valid() {
                return Err("Setting is outside its native limits".into());
            }
            if m.setting_pending(s) {
                return Err("A change to this setting is still pending".into());
            }
            json!(s.current(&m.settings_now(w)))
        }
        Op::RunCommand(path) => {
            let id = commands::id_of(path).ok_or("Choose a registered command")?;
            let target=if matches!(id,"edit.undo"|"edit.redo"){canvas::HISTORY}else{""};
            if !call.part.is_empty() || call.subject!=target {
                return Err(if target.is_empty() {
                    "A desktop command requires an unqualified desktop grant"
                } else {
                    "Undo and redo require a grant for the whole scene history"
                }.into());
            }
            if id.starts_with("workspace.") || id.starts_with("item.workspace-")
                || id.starts_with("item.move-to-workspace-")
            {
                let order = workspace_order();
                if matches!(id, "workspace.move-earlier" | "workspace.move-later") {
                    let at = order.iter().position(|pid| Some(pid) == active.as_ref())
                        .ok_or("Choose a live workspace first")?;
                    if (id == "workspace.move-earlier" && at == 0)
                        || (id == "workspace.move-later" && at + 1 == order.len())
                    {
                        return Err("There is no workspace in that direction".into());
                    }
                }
                if let Some(number) = id.strip_prefix("workspace.select-")
                    .or_else(|| id.strip_prefix("item.workspace-"))
                    .or_else(|| id.strip_prefix("item.move-to-workspace-"))
                    .and_then(|n| n.parse::<usize>().ok())
                    && number > order.len()
                {
                    return Err("Choose an available workspace position".into());
                }
                json!([selection(w), order])
            } else {
                selection(w)
            }
        }
        Op::SaveBindings(_) => json!(w.peek(m.bindings)),
        Op::EditText(id) | Op::EditComponent(id) | Op::SurfaceEffect(id) | Op::RemoveItem(id) => {
            json!(incarnation(id))
        }
        Op::DeleteItems(ids) => json!(ids.iter().map(incarnation).collect::<Vec<_>>()),
        Op::SetSpatial { workspace, .. } => {
            json!(w.peek(m.spatial).and_then(|v| v.get(workspace).copied()))
        }
        Op::MoveWorkspace { id, target } => {
            let rows = w.peek(m.workspaces).unwrap_or_default();
            let live = |id: u32| rows.iter().any(|r| r.id == id);
            if id == target || !live(*id) || !live(*target) {
                return Err("Choose two different live workspaces".into());
            }
            json!(workspace_order())
        }
        Op::RenameWorkspace { id, .. }
        | Op::TrashWorkspace(id)
        | Op::SwitchWorkspace(id)
        | Op::OpenWorkspace { workspace: id, .. } => {
            let rows = w.peek(m.workspaces).unwrap_or_default();
            if matches!(op, Op::TrashWorkspace(_)) && rows.len() <= 1 {
                return Err("Keep at least one live workspace".into());
            }
            let row = rows.into_iter()
                .find(|row| row.id == *id)
                .ok_or("Choose an available workspace")?;
            json!([row.name, row.active])
        }
        Op::RestoreWorkspace(id) => json!(
            w.peek(m.trash)
                .unwrap_or_default()
                .into_iter()
                .find(|row| row.id == *id)
                .ok_or("Choose a trashed workspace")?
                .name
        ),
        Op::FolderChosen { requester, .. } => json!(
            w.peek(m.last_folders)
                .and_then(|v| v.get(requester).cloned())
        ),
        Op::SaveWorkspaceNow => json!(m.settings_now(w)),
        Op::Tutorial(action) => tutorial(w, &m, action)?,
        Op::CreateWorkspace | Op::OpenGallery | Op::AddItem { .. } => Value::Null,
    };
    let guard = nucleus::json::sha256_hex(&(call, active, dependency)).map_err(|e| e.to_string())?;
    let review = match &op {
        Op::RunCommand(path) => {
            let id = commands::id_of(path).ok_or("Choose a registered command")?;
            let entry = commands::table()
                .into_iter()
                .find(|c| c.id.as_ref() == id)
                .ok_or("Unknown command")?;
            if let Some(reason) = commands::unavailable(id, entry.scope, session) {
                return Err(reason.into());
            }
            true
        }
        Op::Set(s) => match s {
            Setting::ConfirmRecords(_) | Setting::ConfirmItems(_) | Setting::RetentionDays(_) => {
                true
            }
            _ => false,
        },
        Op::SaveBindings(bindings) => {
            let table = commands::table();
            let encoded = commands::encode(&table, bindings, None)?;
            if commands::decode(&table, &encoded)? != *bindings {
                return Err("Invalid shortcut binding".into());
            }
            true
        }
        Op::AddItem { kind, .. } => {
            if !KINDS.iter().any(|e| e.kind == kind.as_ref()) {
                return Err("Item kind unavailable".into());
            }
            false
        }
        Op::OpenGallery
        | Op::SaveWorkspaceNow
        | Op::SwitchWorkspace(_)
        | Op::RestoreWorkspace(_)
        | Op::EditText(_)
        | Op::EditComponent(_)
        | Op::SurfaceEffect(_)
        | Op::OpenWorkspace { .. }
        | Op::SetSpatial { .. } => false,
        Op::CreateWorkspace
        | Op::RenameWorkspace { .. }
        | Op::MoveWorkspace { .. }
        | Op::DeleteItems(_)
        | Op::RemoveItem(_)
        | Op::TrashWorkspace(_)
        | Op::Tutorial(_)
        | Op::FolderChosen { .. } => true,
    };
    if apply {
        m.push(op);
    }
    Ok(json!({"review":review,"queued":apply,"readback":"workspace","guard":guard}))
}

#[cfg(test)]
#[test]
fn desktop_catalogue_uses_live_owner_descriptors() {
    use nucleus::geist::{Catalogue, Request};
    let declared = describe(None, false).unwrap();
    let menu = Catalogue::from_reply(&Request::Describe {
        owner: Some("desktop".into()), member: None,
    }, &declared);
    let choice = |member: &str| {
        let mut rows = menu.choices.iter().filter(|(_, row)| row["member"] == member);
        let first = rows.next().unwrap_or_else(|| panic!("Missing {member}"));
        assert!(rows.next().is_none(), "Duplicate {member}");
        serde_json::from_value::<Call>(first.1.clone()).unwrap()
    };
    for member in ["command/edit.undo", "command/edit.redo", "topology/undo"] {
        assert_eq!(choice(member).subject, canvas::HISTORY);
    }
    assert_eq!(choice("command/view.overview").subject, "");
    for family in ["simulation-native", "simulation-command", "fiote-voice", "space-navigation",
        "sync-directory", "controller-service"] {
        for member in declared[family].as_array().unwrap() {
            let call = choice(&format!("{family}/{}", member.as_str().unwrap()));
            assert!(call.subject.is_empty() && call.part.is_empty());
        }
    }
    assert_eq!(choice("video/Pause").args, json!({"Pause":null}));
    assert_eq!(choice("call-start/Join").args["inputs"], json!({}));
    assert_eq!(choice("fiote-voice/Listen").args, Value::Null);
    assert_eq!(choice("sync-request/Access").args, Value::Null);
    assert_eq!(choice("space-navigation/Load").args, json!({}));
    assert_eq!(choice("space-navigation/Region").args, Value::Null);
    assert_eq!(choice("space-navigation/Search").args, json!({"query":null}));
    assert!(choice("desktop-preferences/focus").args.get("click").is_some());
}
