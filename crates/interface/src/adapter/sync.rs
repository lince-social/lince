mod actors;
mod lesson_files;
mod location;
mod organ;
#[cfg(target_os = "linux")]
mod portal;
mod transfers;
mod workspace;
use super::{
    Adapter,
    runs::{Outcome, RunCtx},
};
use crate::bus::{MutationId, Progress, Reply};
use cell::CellRuntime;
use engine::{
    actions::Action,
    file_grants::{GrantToken, Mode, Scope},
};
use lince_sync::{self as ui, Page, Request};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Mutex;
#[derive(Clone, Default)]
pub(crate) struct Sessions(
    Arc<Mutex<workspace::Connections>>,
    Option<PathBuf>,
    Arc<Mutex<engine::file_sync::FileSyncState>>,
    Done,
);
pub(crate) use workspace::RemoteRows;
#[derive(Clone)]
struct Done(Arc<tokio::sync::watch::Sender<u64>>);
impl Default for Done {
    fn default() -> Self {
        Self(Arc::new(tokio::sync::watch::channel(0).0))
    }
}
impl Sessions {
    pub(super) fn new(sample_directory: Option<PathBuf>) -> Self {
        Self(
            Default::default(),
            sample_directory,
            Default::default(),
            Default::default(),
        )
    }

    pub(in crate::adapter) async fn publish_shader(
        &self,
        organ: &str,
        uid: String,
        catalog: nucleus::shader_effect::Extension,
    ) -> Result<u64, String> {
        workspace::publish_shader(self, organ, uid, catalog).await
    }

    pub(in crate::adapter) async fn act(
        &self,
        organ: &str,
        action: Action,
    ) -> Result<Value, String> {
        workspace::remote_act(self, organ, action).await
    }

    pub(in crate::adapter) async fn extension(
        &self,
        organ: &str,
        uid: &str,
        namespace: &str,
    ) -> Result<Option<Value>, String> {
        workspace::extension(self, organ, uid, namespace).await
    }

    pub(crate) async fn subscribe(
        &self,
        organ: &str,
        query: protein::Protein,
    ) -> Result<RemoteRows, String> {
        workspace::subscribe(self, organ, query).await
    }
}
impl Adapter {
    pub(super) fn sync_run(&mut self, id: MutationId, spec: &str) -> bool {
        let source = super::lock(&self.interner).cell_namespace().cloned();
        let Some(request) = crate::sync::take(spec, id, source.as_ref()) else {
            return false;
        };
        let cell = self.runtime.clone();
        let sessions = self.sharing.clone();
        let practice = source.is_some();
        let done = (!matches!(request, Ok(Request::Watch(_)))).then(|| self.sharing.3.clone());
        self.runs.start(id, false, move |ctx| {
            Box::pin(async move {
                let outcome = execute(cell, sessions, practice, request?, ctx).await;
                if let Some(done) = done {
                    done.0.send_modify(|n| *n = n.wrapping_add(1));
                }
                outcome
            })
        });
        true
    }
}
pub(super) fn start_location(
    handle: &tokio::runtime::Handle,
    cell: CellRuntime,
    physical: bool,
) -> Option<tokio::task::JoinHandle<()>> {
    if !physical {
        return None;
    }
    #[cfg(target_os = "linux")]
    return Some(handle.spawn(async move {
        loop {
            cell.engine.wait_for_device_location().await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let sources: Vec<_> = cell
                .engine
                .location_sources()
                .await
                .into_iter()
                .filter(|s| s.settings.source_kind == nucleus::location::SourceKind::Device)
                .collect();
            if !sources.is_empty() && portal::capture(&cell.engine, &sources).await.is_err() {
                cell.engine.location_device_unavailable_for(&sources).await;
            }
        }
    }));
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (handle, cell);
        None
    }
}
fn strerr<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}
pub(super) fn granted(
    cell: &CellRuntime,
    key: &str,
    mode: Mode,
    scope: Option<Scope>,
) -> Result<PathBuf, String> {
    let token = key
        .strip_prefix("file:")
        .and_then(GrantToken::parse)
        .ok_or("Choose a file or directory first")?;
    let grant = cell
        .engine
        .file_grants
        .grant(token)
        .ok_or("File grant expired")?;
    if scope.is_some_and(|s| s != grant.scope)
        || !(grant.mode == mode || mode == Mode::Read && grant.mode == Mode::ReadWrite)
    {
        return Err("Choose a file or folder with the requested access".into());
    }
    let path = &grant.path;
    let strict = if mode == Mode::Create {
        path.parent().ok_or("Invalid destination")?
    } else {
        path.as_path()
    };
    if std::fs::canonicalize(strict).map_err(strerr)? != strict {
        return Err("The selected location changed".into());
    }
    Ok(grant.path)
}
async fn act(cell: &CellRuntime, action: Action) -> Result<Value, String> {
    let result = cell.engine.act(action, None).await.map_err(strerr)?;
    Ok(result
        .data
        .unwrap_or_else(|| json!({"created":result.created,"warnings":result.warnings})))
}
async fn query(cell: &CellRuntime, q: Value) -> Result<Vec<Value>, String> {
    super::boards::run(&cell.engine, q).await
}
async fn signed_query(cell: &CellRuntime, q: Value) -> Result<Vec<Value>, String> {
    let query: protein::Protein = serde_json::from_value(q).map_err(strerr)?;
    let signer = if protein::uses_signer(&query) {
        cell.engine.signer_actor_uid().await
    } else {
        None
    };
    protein::execute_for_with_signer(&cell.engine.store, &query, None, signer.as_deref())
        .await
        .map_err(strerr)
}
async fn local_folder(cell: &CellRuntime) -> Result<Value, String> {
    let Some(organ) = store::organs::local(&cell.engine.store.pool)
        .await
        .map_err(strerr)?
    else {
        return Ok(Value::Null);
    };
    let mut cfg =
        store::records::get_extension(&cell.engine.store.pool, &organ.uid, "lince.file_sync")
            .await
            .map_err(strerr)?
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
    if cfg["enabled"] == true {
        cfg["checked"] = json!(cell.engine.file_sync_has_ticked(&organ.uid));
        cfg["conflicts"] = json!(cell.engine.file_sync_conflicts(&organ.uid));
    }
    Ok(cfg)
}

fn fresh_origin() -> String {
    let id = nucleus::new_uid("sync");
    id.replace('_', "-").to_ascii_lowercase()
}
async fn snapshot(cell: &CellRuntime, page: Page, practice: bool) -> Result<Value, String> {
    Ok(match page {
        Page::Directory => {
            let config = local_folder(cell).await?;
            let directories = cell.engine.directory_sync_statuses().await.map_err(strerr)?;
            let proteins = query(cell, json!({"source":"record","where":[{"kind_eq":"protein"},{"quantity_gt":"0"}],"fields":["uid","head"],"order":[{"asc":"head"}]})).await?;
            json!({ "config": config, "proteins": proteins, "directories": directories })
        }
        Page::Offers => act(cell, Action::PendingOffers).await?,
        Page::Files => {
            let wire = cell.wire.read().await.clone();
            let targets = if let Some(wire) = wire {
                wire.blob_targets().await.map_err(strerr)?
            } else {
                vec![]
            };
            json!({"targets":targets,"transfers":cell.engine.blob_transfers().await.map_err(strerr)?})
        }
        Page::Plugins => {
            if practice {
                json!({"diagnostics":["Native plugin processes require the owner's Cell."]})
            } else {
                serde_json::to_value(cell.engine.plugin_catalog().await.map_err(strerr)?)
                    .map_err(strerr)?
            }
        }
        Page::Access => json!(query(cell, json!({"source":"auth"})).await?),
        Page::Transfers => transfers::snapshot(cell).await?,
        Page::Organs => organ::snapshot(cell).await?,
        Page::Location => {
            json!({"records":query(cell,json!({"source":"record","fields":["uid","head","kind"],"limit":512})).await?})
        }
        Page::Workspace => workspace::list(cell).await?,
    })
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Poll {
    Never,
    Nearby,
    Read,
}
fn poll(page: Page, data: &Value) -> Poll {
    let any = |v: &Value| v.as_array().is_some_and(|a| !a.is_empty());
    match page {
        Page::Access | Page::Workspace => Poll::Never,
        Page::Offers => {
            if ["pending", "moves", "refusals", "transfers", "replicas"]
                .iter()
                .any(|k| any(&data[k]))
            {
                Poll::Read
            } else {
                Poll::Never
            }
        }
        Page::Directory => {
            if data["config"]["enabled"] == true
                || data["directories"]
                    .as_array()
                    .is_some_and(|d| d.iter().any(|d| d["settings"]["enabled"] == true))
            {
                Poll::Read
            } else {
                Poll::Never
            }
        }
        Page::Files => {
            if data["transfers"].as_array().is_some_and(|t| {
                t.iter()
                    .any(|t| matches!(t["state"].as_str(), Some("offered" | "accepted")))
            }) {
                Poll::Read
            } else {
                Poll::Nearby
            }
        }
        Page::Plugins => {
            if ["packages", "bindings", "deliveries"]
                .iter()
                .any(|k| any(&data[k]))
            {
                Poll::Read
            } else {
                Poll::Never
            }
        }
        Page::Transfers => {
            if any(&data["transfers"]) {
                Poll::Read
            } else {
                Poll::Never
            }
        }
        Page::Organs => {
            if data["organs"]
                .as_array()
                .is_some_and(|o| o.iter().any(|o| o["contact"].is_object()))
            {
                Poll::Read
            } else {
                Poll::Nearby
            }
        }
        Page::Location => Poll::Read,
    }
}
async fn rest(
    cell: &CellRuntime,
    poll: Poll,
    nearby: &[nucleus::nearby::NearbyPeer],
    changed: impl std::future::Future<Output = ()>,
    mut notices: tokio::sync::watch::Receiver<u64>,
    mut done: tokio::sync::watch::Receiver<u64>,
) {
    tokio::pin!(changed);
    loop {
        tokio::select! {
            _=&mut changed=>return,
            Ok(())=notices.changed()=>return,
            Ok(())=done.changed()=>return,
            _=tokio::time::sleep(Duration::from_secs(5)),if poll!=Poll::Never=>if poll==Poll::Read||cell.engine.nearby_peers()!=nearby{return},
        }
    }
}
#[cfg(test)]
pub(crate) async fn compose_for_test(cell:CellRuntime,id:MutationId,request:Request)->Reply {
    assert!(matches!(request,Request::Transfer(ui::transfer::Command::Compose{..})));
    let (mut runs,mut heard)=super::runs::Runs::new();
    runs.start(id,false,move |ctx|Box::pin(execute(cell,Sessions::default(),false,request,ctx)));
    let (done,outcome)=tokio::time::timeout(Duration::from_secs(10),heard.ends.recv()).await.unwrap().unwrap();
    assert_eq!(done,id);
    outcome.unwrap().unwrap()
}

async fn execute(
    cell: CellRuntime,
    sessions: Sessions,
    practice: bool,
    request: Request,
    ctx: RunCtx,
) -> Outcome {
    let v = match request {
        Request::Watch(page) => {
            let mut previous = None;
            loop {
                let changed = ctx.changed();
                let mut notices = cell.engine.watch_notifications();
                notices.borrow_and_update();
                let mut done = sessions.3.0.subscribe();
                done.borrow_and_update();
                let nearby = cell.engine.nearby_peers();
                let data = snapshot(&cell, page, practice).await?;
                let poll = poll(page, &data);
                if previous.as_ref() != Some(&data) {
                    let data = Arc::new(data);
                    previous = Some((*data).clone());
                    ctx.progress(Progress {
                        partial: Some(Reply::new(ui::Data(data))),
                        ..Default::default()
                    });
                }
                rest(&cell, poll, &nearby, changed, notices, done).await;
                if ctx.stopped() {
                    return Ok(None);
                }
            }
        }
        Request::Access(ui::access::Command(v)) if v["action"] == "actor-record" => {
            actors::record(&cell, &v).await?
        }
        Request::Access(ui::access::Command(v)) if v.get("profile").is_some() => {
            actors::save(&cell, v).await?
        }
        Request::Access(ui::access::Command(v)) => {
            if !matches!(
                v["action"].as_str(),
                Some(
                    "create-user"
                        | "update-user"
                        | "delete-user"
                        | "assign-roles"
                        | "assign-organ-role"
                        | "create-role"
                        | "rename-role"
                        | "delete-role"
                        | "grant-permission"
                        | "revoke-permission"
                        | "set-role-policy"
                        | "set-person-standing"
                        | "inspect-record-authority"
                )
            ) {
                return Err("Unknown access operation".into());
            }
            act(&cell, serde_json::from_value(v).map_err(strerr)?).await?
        }
        Request::Directory(ui::directory::Command::PracticeFile { edit }) => {
            lesson_files::apply(&cell, &sessions, edit).await?
        }
        Request::Directory(op) => directories(&cell, op).await?,
        Request::Offer(op) => act(&cell, offer(op)).await?,
        Request::Blob(op) => blobs(&cell, op).await?,
        Request::Plugin(op) => {
            if practice {
                return Err("Native plugins require the owner's Cell".into());
            }
            let op = match op {
                ui::plugins::Command::Install(grant) => nucleus::plugins::Command::Install {
                    directory: granted(&cell, &grant, Mode::Read, Some(Scope::Folder))?
                        .to_str()
                        .ok_or("Choose a UTF-8 directory")?
                        .into(),
                },
                ui::plugins::Command::Operation(v) => {
                    if v["operation"] == "install" {
                        return Err("Choose a plugin directory".into());
                    }
                    serde_json::from_value(v).map_err(strerr)?
                }
            };
            cell.engine
                .plugin_command(op, None)
                .await
                .map_err(strerr)?
                .data
                .unwrap_or_default()
        }
        Request::Transfer(
            cmd @ (ui::transfer::Command::SettlementPreview { .. }
            | ui::transfer::Command::BulkCompletionPreview { .. }),
        ) => return transfers::preview(&cell, cmd, ctx).await,
        Request::Transfer(cmd) => transfers::execute(&cell, cmd).await?,
        Request::Organ(cmd) => organ::execute(&cell, &sessions, cmd, !practice).await?,
        Request::Location(ui::location::Command::Reference { reference, person }) => {
            return location::observe(&cell, Some(reference), String::new(), person, ctx).await;
        }
        Request::Location(ui::location::Command::FollowController { record, person }) => {
            return location::observe(&cell, None, record, person, ctx).await;
        }
        Request::Location(cmd) => tokio::time::timeout(
            Duration::from_secs(32),
            location::execute(&cell, cmd, practice),
        )
        .await
        .map_err(|_| "Location request timed out")??,
        Request::Workspace(ui::workspace::Command::BoardFeed { host, query }) => {
            return workspace::board_feed(&sessions, host, query, ctx).await;
        }
        Request::Workspace(ui::workspace::Command::FollowProtein { host, query }) => {
            return workspace::protein_feed(&sessions, host, query, ctx).await;
        }
        Request::Workspace(ui::workspace::Command::Follow {
            host,
            workspace,
            permitted,
        }) => return workspace::follow(&cell, &sessions, host, workspace, permitted, ctx).await,
        Request::Workspace(cmd) => workspace::execute(&cell, &sessions, cmd).await?,
    };
    Ok(Some(Reply::new(ui::ResultData {
        value: v,
        message: "Request completed".into(),
    })))
}
async fn directories(cell: &CellRuntime, cmd: ui::directory::Command) -> Result<Value, String> {
    use engine::file_sync::{DirectorySync, FileFormat, Request};
    use ui::directory::Command::*;
    let format = |s: &str| match s {
        "markdown" => Ok(FileFormat::Markdown),
        "lingua" => Ok(FileFormat::Lingua),
        _ => Err("Choose Markdown or Lingua"),
    };
    let path = |folder: String| {
        granted(cell, &folder, Mode::ReadWrite, Some(Scope::Folder))?
            .into_os_string()
            .into_string()
            .map_err(|_| "Choose a UTF-8 directory".to_string())
    };
    let interval_secs = |text: &str| {
        text.trim()
            .parse::<u64>()
            .ok()
            .filter(|s| (1..=86400).contains(s))
            .ok_or("Choose a file sync interval between 1 and 86400 seconds")
    };
    let request = match cmd {
        PracticeFile { .. } => return Err("Open the practice file controls".into()),
        Enable(enabled) => return act(cell, Action::SetFileSyncEnabled { enabled }).await,
        Save {
            protein,
            folder,
            format: f,
            interval,
        } => {
            let cfg = local_folder(cell).await?;
            let enabled = cfg["enabled"] == true || cfg["path"].as_str().is_none_or(str::is_empty);
            let path = match folder {
                Some(g) => path(g)?,
                None => cfg["path"]
                    .as_str()
                    .ok_or("Choose a sync folder")?
                    .to_owned(),
            };
            return act(
                cell,
                Action::ConfigureFileSync {
                    protein,
                    path,
                    format: format(&f)?,
                    enabled,
                    interval_secs: Some(interval_secs(&interval)?),
                },
            )
            .await;
        }
        Binding {
            uid,
            create,
            name,
            folder,
            protein,
            format: f,
            enabled,
            interval,
        } => {
            let path = match folder {
                Some(g) => path(g)?,
                None if !create => {
                    cell.engine
                        .directory_sync_statuses()
                        .await
                        .map_err(strerr)?
                        .into_iter()
                        .find(|s| s.settings.uid == uid)
                        .ok_or("Directory binding no longer exists")?
                        .settings
                        .path
                }
                None => return Err("Choose a sync folder".into()),
            };
            Request::Save {
                settings: DirectorySync {
                    uid: if create && uid.is_empty() {
                        fresh_origin()
                    } else {
                        uid
                    },
                    name,
                    path,
                    protein,
                    format: format(&f)?,
                    enabled,
                    interval_secs: interval_secs(&interval)?,
                },
                create,
            }
        }
        Remove(uid) if uid == nucleus::sync::PERSONAL_FILE_ORIGIN => {
            let organ = store::organs::local(&cell.engine.store.pool)
                .await
                .map_err(strerr)?
                .ok_or("Local Organ is unavailable")?;
            return act(
                cell,
                Action::SetExtension {
                    target: organ.uid,
                    namespace: "lince.file_sync".into(),
                    fds: json!({"enabled":false}),
                },
            )
            .await;
        }
        Remove(uid) => Request::Remove { uid },
        SetEnabled { uid, enabled } => Request::SetEnabled { uid, enabled },
    };
    act(cell, Action::DirectorySync { request }).await
}
fn offer(command: ui::offers::Command) -> Action {
    use ui::offers::Command::*;
    match command {
        Preview { record, target } => Action::PreviewRecordMove { record, target },
        Send {
            record,
            target,
            hash,
        } => Action::MoveRecordTo {
            record,
            target,
            expected_preview: Some(hash),
        },
        Thread { id, accept: true } => Action::AcceptThreadInvite { invite: id },
        Thread { id, accept: false } => Action::DeclineThreadInvite { invite: id },
        Replica { root, target } => Action::CancelReplicaOffer { root, target },
        Move { id, accept } => Action::AnswerRecordMove { offer: id, accept },
        CancelMove(record) => Action::CancelRecordMove { record },
        Transfer {
            id,
            person,
            transfer,
            revision,
            accept: true,
        } => Action::AcceptTransferInvitation {
            invitation: id,
            expected_revision: revision,
            request_id: nucleus::new_uid("request"),
            transfer: Some(transfer),
            person: Some(person),
        },
        Transfer {
            id,
            person,
            transfer,
            accept: false,
            ..
        } => Action::RejectTransferInvitation {
            invitation: id,
            request_id: nucleus::new_uid("request"),
            transfer: Some(transfer),
            person: Some(person),
        },
    }
}
async fn blobs(cell: &CellRuntime, cmd: ui::blobs::Command) -> Result<Value, String> {
    use ui::blobs::Command::*;
    match cmd {
        Send { sources, recipient } => {
            let paths = sources
                .iter()
                .map(|s| granted(cell, s, Mode::Read, None))
                .collect::<Result<_, _>>()?;
            let wire = cell
                .wire
                .read()
                .await
                .clone()
                .ok_or("Peer connection unavailable")?;
            Ok(json!({"id":wire.send_blob_copy(&recipient,paths).await.map_err(strerr)?}))
        }
        Accept { id, directory } => {
            let path = granted(cell, &directory, Mode::ReadWrite, Some(Scope::Folder))?;
            cell.engine
                .accept_blob_copy(&id, &path)
                .await
                .map_err(strerr)?;
            Ok(Value::Null)
        }
        Stop(id) => {
            cell.engine.stop_blob_copy(&id).await.map_err(strerr)?;
            Ok(Value::Null)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    mod xeno_iris;
    async fn test_cell() -> CellRuntime {
        let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
        store::organs::ensure_local(&engine.store.pool, "http://local")
            .await
            .unwrap();
        CellRuntime {
            store: engine.store.clone(),
            engine,
            speech: None,
            lanes: Default::default(),
            wire: Default::default(),
            commands: Default::default(),
            information: None,
            fiote: None,
        }
    }

    #[tokio::test]
    async fn xeno_updates_a_local_profile_without_revealing_login_secrets() {
        let cell = test_cell().await;
        store::auth::ensure_role(&cell.store.pool, "Reader").await.unwrap();
        let created = actors::save(&cell, json!({
            "action":"create-user","username":"ana","name":"Ana","password":"hunter2","role":"Reader",
            "profile":{"revision":0,"description":"Editor"}
        })).await.unwrap();
        let user = created["created"].as_str().unwrap();
        use lince_fiote_castle::session::iris::{Appearance, SCHEMA};
        let saved = store::records::get_extension(&cell.store.pool, user, SCHEMA)
            .await.unwrap().unwrap();
        let generated = serde_json::from_value::<Appearance>(saved.clone()).unwrap();
        assert!(generated.valid() && generated.portrait.is_some());
        let actor = actors::record(&cell, &json!({"person":user})).await.unwrap();
        assert!(!actor.to_string().contains("hunter2"));
        let find = |list:Value|list.as_array().unwrap().iter().find(|r|r["id"]==user).unwrap().clone();
        let row = find(snapshot(&cell, Page::Access, false).await.unwrap());
        assert_eq!(row["description"],"Editor");
        assert_eq!(row["profile_revision"],1);
        let change = json!({
            "action":"update-user","user":user,"name":"Ana Lee","username":"ana","password":"",
            "profile":{"revision":1,"description":"Designer"}
        });
        actors::save(&cell, change.clone()).await.unwrap();
        assert!(actors::save(&cell,change).await.is_err());
        let row = find(snapshot(&cell, Page::Access, false).await.unwrap());
        assert_eq!(store::records::get_extension(&cell.store.pool, user, SCHEMA).await.unwrap(), Some(saved));
        assert_eq!(row["description"],"Designer");
        assert_eq!(row["profile_revision"],2);
    }

    #[tokio::test]
    async fn xeno_follows_role_ids_permissions_and_revisions_after_each_write() {
        let cell = test_cell().await;
        let role = act(
            &cell,
            Action::CreateRole {
                name: "Editors".into(),
            },
        )
        .await
        .unwrap();
        let id = role["created"].as_str().unwrap().to_owned();
        let find = |snapshot: Value| {
            snapshot
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["kind"] == "role" && r["id"] == id)
                .cloned()
        };
        let initial = snapshot(&cell, Page::Access, false).await.unwrap();
        let catalog = initial
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == "permission_catalog")
            .unwrap();
        assert_eq!(catalog["local"], true);
        assert!(
            catalog["assignable"]
                .as_array()
                .unwrap()
                .iter()
                .any(|key| key == "record:read")
        );
        let row = find(initial).unwrap();
        assert!(row["assign"] == true && row["delete"] == true && row["update"] == true);
        act(
            &cell,
            Action::GrantPermission {
                role: "Editors".into(),
                permission: "record:read".into(),
            },
        )
        .await
        .unwrap();
        let row = find(snapshot(&cell, Page::Access, false).await.unwrap()).unwrap();
        assert!(
            row["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|key| key == "record:read")
        );
        let role = id.parse().unwrap();
        act(
            &cell,
            Action::RenameRole {
                role,
                name: "Review".into(),
                expected_revision: row["revision"].as_i64().unwrap(),
            },
        )
        .await
        .unwrap();
        let renamed = find(snapshot(&cell, Page::Access, false).await.unwrap()).unwrap();
        assert_eq!(renamed["name"], "Review");
        assert!(
            act(
                &cell,
                Action::DeleteRole {
                    role,
                    expected_revision: row["revision"].as_i64().unwrap()
                }
            )
            .await
            .is_err()
        );
        act(
            &cell,
            Action::RevokePermission {
                role: "Review".into(),
                permission: "record:read".into(),
            },
        )
        .await
        .unwrap();
        let revoked = find(snapshot(&cell, Page::Access, false).await.unwrap()).unwrap();
        assert!(
            !revoked["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|key| key == "record:read")
        );
        act(
            &cell,
            Action::DeleteRole {
                role,
                expected_revision: revoked["revision"].as_i64().unwrap(),
            },
        )
        .await
        .unwrap();
        assert!(find(snapshot(&cell, Page::Access, false).await.unwrap()).is_none());
    }

    #[tokio::test]
    async fn xeno_rechecks_a_paired_organ_before_removing_its_local_record() {
        let cell = test_cell().await;
        let pool = &cell.store.pool;
        let sessions = Sessions::default();
        let uid = nucleus::new_uid("r");
        store::organs::add_contact(pool, &uid, None, "North", "https://north.example", 1)
            .await
            .unwrap();
        let current = store::organs::contact(pool, &uid).await.unwrap().unwrap();
        let forget = |head: &str| {
            organ::execute(
                &cell,
                &sessions,
                ui::organ::Command::Act(json!({
                    "action":"forget-organ-contact","target":uid,
                    "expected_contact":{"head":head,"node_id":current.node_id,"trust":current.trust}
                })),
                false,
            )
        };
        assert!(forget("Old name").await.is_err());
        assert!(store::organs::contact(pool, &uid).await.unwrap().is_some());
        forget("North").await.unwrap();
        assert!(store::organs::contact(pool, &uid).await.unwrap().is_none());
        assert!(store::organs::local(pool).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn xeno_registration_is_address_only_and_round_trips_through_the_overview() {
        let cell = test_cell().await;
        let sessions = Sessions::default();
        let run = |v| organ::execute(&cell, &sessions, ui::organ::Command::Act(v), false);
        assert!(
            run(json!({"action":"register-organ","head":"  ","body":"url"}))
                .await
                .is_err()
        );
        assert!(
            run(json!({"action":"create-record","kind":"person","head":"test"}))
                .await
                .is_err()
        );
        let registered = run(json!({"action":"register-organ","head":"North","body":"https://north.example","kind":"person","slug":"local-organ"})).await.unwrap();
        let id = registered["created"].as_str().unwrap();
        let data = organ::snapshot(&cell).await.unwrap();
        let row = data["organs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["uid"] == id)
            .unwrap();
        let local = store::organs::local(&cell.store.pool)
            .await
            .unwrap()
            .unwrap();
        assert!(
            run(json!({"action":"delete-record","target":local.uid}))
                .await
                .is_err()
        );
        assert!(row["contact"].is_null());
        assert_ne!(row["slug"], "local-organ");
        let address = |row: &Value| json!({"head":row["head"],"body":row["body"]});
        let reviewed = address(row);
        run(json!({
            "action":"edit-record-text","target":id,"head":"East","body":"https://east.example",
            "expected_address":reviewed
        }))
        .await
        .unwrap();
        let data = organ::snapshot(&cell).await.unwrap();
        let updated = data["organs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["uid"] == id)
            .unwrap();
        assert_eq!(
            address(updated),
            json!({"head":"East","body":"https://east.example"})
        );
        assert_eq!(
            run(json!({"action":"delete-record","target":id,"expected_address":reviewed}))
                .await
                .unwrap_err(),
            "The address changed. Review it again."
        );
        run(json!({"action":"delete-record","target":id,"expected_address":address(updated)}))
            .await
            .unwrap();
        let data = organ::snapshot(&cell).await.unwrap();
        assert!(
            data["organs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["uid"] != id)
        );
    }

    #[tokio::test]
    async fn folder_commands_round_trip_through_the_castle_snapshot() {
        use ui::directory::Command::*;
        let cell = test_cell().await;
        let grant = |dir: &tempfile::TempDir| {
            cell.engine
                .file_grants
                .mint(
                    dir.path(),
                    Mode::ReadWrite,
                    Scope::Folder,
                    engine::file_grants::Origin::Picked,
                    false,
                )
                .unwrap()
                .source("")
        };
        let personal = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let file = personal.path().join("note.md");
        std::fs::write(&file, "keep").unwrap();
        let configure = |folder, seconds: &str| Save {
            folder,
            protein: String::new(),
            format: "markdown".into(),
            interval: seconds.into(),
        };
        directories(&cell, configure(Some(grant(&personal)), "11"))
            .await
            .unwrap();
        directories(&cell, Enable(false)).await.unwrap();
        directories(&cell, configure(None, "29")).await.unwrap();
        directories(
            &cell,
            Binding {
                uid: String::new(),
                create: true,
                name: "Trails".into(),
                folder: Some(grant(&project)),
                protein: None,
                format: "lingua".into(),
                enabled: true,
                interval: "5".into(),
            },
        )
        .await
        .unwrap();
        let data = snapshot(&cell, Page::Directory, false).await.unwrap();
        assert_eq!(data["config"]["enabled"], false);
        assert_eq!(data["config"]["interval_secs"], 29);
        let uid = data["directories"][0]["settings"]["uid"].as_str().unwrap();
        assert!(nucleus::sync::valid_file_origin(uid));
        directories(&cell, Remove("personal".into())).await.unwrap();
        let data = snapshot(&cell, Page::Directory, false).await.unwrap();
        assert!(data["config"]["path"].is_null());
        assert_eq!(data["directories"][0]["settings"]["uid"], uid);
        assert_eq!(std::fs::read_to_string(file).unwrap(), "keep");
        directories(&cell, Remove(uid.into())).await.unwrap();
        let data = snapshot(&cell, Page::Directory, false).await.unwrap();
        assert_eq!(data["directories"], json!([]));
    }

    #[test]
    fn a_page_at_rest_reads_again_only_while_it_changes_on_its_own() {
        let at = |page, data: Value| poll(page, &data);
        assert!(at(Page::Access, json!([{"username":"owner"}])) == Poll::Never);
        assert!(at(Page::Workspace, json!({"workspaces":[{"uid":"w"}]})) == Poll::Never);
        assert!(
            at(
                Page::Offers,
                json!({"pending":[],"moves":[],"refusals":[],"transfers":[],"replicas":[]})
            ) == Poll::Never
        );
        assert!(at(Page::Offers, json!({"pending":[{"kind":"move"}]})) == Poll::Read);
        assert!(
            at(
                Page::Directory,
                json!({"config":{"enabled":false},"directories":[{"settings":{"enabled":false}}]})
            ) == Poll::Never
        );
        assert!(
            at(
                Page::Directory,
                json!({"config":{},"directories":[{"settings":{"enabled":true}}]})
            ) == Poll::Read
        );
        assert!(
            at(
                Page::Directory,
                json!({"config":{"enabled":true},"directories":[]})
            ) == Poll::Read
        );
        assert!(
            at(
                Page::Files,
                json!({"targets":[],"transfers":[{"state":"completed"}]})
            ) == Poll::Nearby
        );
        assert!(
            at(
                Page::Files,
                json!({"targets":[],"transfers":[{"state":"accepted"}]})
            ) == Poll::Read
        );
        assert!(
            at(
                Page::Plugins,
                json!({"packages":[],"bindings":[],"deliveries":[],"diagnostics":["x"]})
            ) == Poll::Never
        );
        assert!(at(Page::Plugins, json!({"packages":[{"id":"p"}]})) == Poll::Read);
        assert!(at(Page::Transfers, json!({"context":{},"transfers":[]})) == Poll::Never);
        assert!(
            at(
                Page::Transfers,
                json!({"context":{},"transfers":[{"uid":"t"}]})
            ) == Poll::Read
        );
        assert!(
            at(
                Page::Organs,
                json!({"organs":[{"slug":"local-organ","contact":null}]})
            ) == Poll::Nearby
        );
        assert!(
            at(
                Page::Organs,
                json!({"organs":[{"slug":"local-organ"},{"contact":{"trust":"known"}}]})
            ) == Poll::Read
        );
    }
}
