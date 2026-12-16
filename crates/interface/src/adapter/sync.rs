//! Requests are resolved only by the Cell that owns their originating placement.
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
/// The sharing requests that ended, counted: a page at rest reads again after one (a copy
/// offered, a plugin command), as some change things with no change in the data.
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

    /// Publishes through the session authenticated for this Organ in this Cell.
    pub(in crate::adapter) async fn publish_shader(
        &self,
        organ: &str,
        uid: String,
        catalog: nucleus::shader_effect::Extension,
    ) -> Result<u64, String> {
        workspace::publish_shader(self, organ, uid, catalog).await
    }

    /// An action in Organ `organ` through the session authenticated for it in this Cell (another
    /// Organ's Record edited from its card: its effect, its extensions); its answer's data.
    pub(in crate::adapter) async fn act(
        &self,
        organ: &str,
        action: Action,
    ) -> Result<Value, String> {
        workspace::remote_act(self, organ, action).await
    }

    /// Record `uid`'s extension `namespace` in Organ `organ`, `None` when it has none.
    pub(in crate::adapter) async fn extension(
        &self,
        organ: &str,
        uid: &str,
        namespace: &str,
    ) -> Result<Option<Value>, String> {
        workspace::extension(self, organ, uid, namespace).await
    }

    /// The Organ's signed live session, shared by remote Protein readers.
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
            // Keep the portal retry delay, then recheck grants and lease expiry.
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
    None
}
fn strerr<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}
fn granted(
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
/// A query as the old interface's own session ran it: with the installed signer's Person for the
/// sources that answer by it (the Transfers, their settlement and completion reviews).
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
async fn config(cell: &CellRuntime) -> Result<Value, String> {
    Ok(query(cell,json!({"source":"record","where":[{"slug_eq":"local-organ"}],"fields":["uid","extension"],"include":{"extension":{"namespace":"lince.file_sync"}}})).await?.into_iter().next().unwrap_or_default()["extension"].clone())
}
async fn snapshot(cell: &CellRuntime, page: Page, practice: bool) -> Result<Value, String> {
    Ok(match page {
        Page::Directory => {
            json!({"config":config(cell).await?,"proteins":query(cell,json!({"source":"record","where":[{"kind_eq":"protein"},{"quantity_gt":"0"}],"fields":["uid","head"],"order":[{"asc":"head"}]})).await?,"directories":cell.engine.directory_sync_statuses().await.map_err(strerr)?})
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
/// How a page at rest learns of what changes with no change in the data.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Poll {
    /// Nothing does: it reads again on a change in the data, a notification or a request's end.
    Never,
    /// Only the peers nearby, which come and go with no change in the data: they are looked at
    /// in memory every 5 s, and the page read again when they changed.
    Nearby,
    /// The page is read again every 5 s (the old interval), while what it shows changes on its
    /// own: a folder sync's conflicts, a copy's progress, plugin processes, contacts' state,
    /// Transfers' deadlines.
    Read,
}
/// What `data`, a `page`'s newest answer, needs to stay current at rest.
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
/// Waits until `page` should be read again: a change in the data (`changed`), a notification, a
/// sharing request's end, or what [`poll`] asks for.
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
    // Only a pure, in-memory composer can leave the detached fixture.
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
        Request::Access(ui::access::Command(v)) => {
            if !matches!(
                v["action"].as_str(),
                Some(
                    "create-user"
                        | "update-user"
                        | "delete-user"
                        | "assign-roles"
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
            let cfg = config(cell).await?;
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
                    enabled: true,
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
                        nucleus::new_uid("r")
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
    /// At rest a page reads again on its own only while what it shows changes with no change in
    /// the data; a new Cell's pages (nothing synced, copied, installed or transferred) never do.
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
