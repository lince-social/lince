use crate::store::{ComponentKinds, Entry};
use cell::owner_backup::{BackupRequest, Passphrase};
use lince_content::{bus::MutationId, reactive::RtExt, vocab::ItemId, world::World};
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_sync::{self as ui, Page};
use lince_workspace::model::StoreGroup;
use std::{
    collections::HashMap,
    path::Path,
    rc::Rc,
    sync::{Arc, LazyLock, Mutex, mpsc},
    time::{Duration, Instant},
};
pub const SYNC: Entry = Entry {
    size: [520., 540.],
    ..entry(
        "sync.castle",
        "Sync Castle",
        "Manage folder and plugin syncs, review activity and exchange files.",
    )
};
pub const ACCESS: Entry = Entry {
    size: [520., 540.],
    ..entry(
        "sync.access",
        "Access Control",
        "Manage users, Roles, permissions and standing.",
    )
};
pub const TRANSFERS: Entry = Entry {
    size: [1140., 820.],
    ..entry(
        "sync.transfers",
        "Transfer Castle",
        "Prepare and review transfers, deliveries and receipts.",
    )
};
pub const ORGAN: Entry = Entry {
    size: [520., 540.],
    ..entry(
        "sync.organs",
        "Organ Castle",
        "Manage contacts, nearby Organs, pairing, discovery and social activity.",
    )
};
pub const LOCATION: Entry = entry(
    "sync.location",
    "Location",
    "Manage saved places, location sessions and invitations.",
);
const SHARED_HOST: &str = "sync.shared-host";
pub(crate) const OPEN_SOURCES: &str = "sync.open-sources";
const fn entry(kind: &'static str, name: &'static str, description: &'static str) -> Entry {
    Entry {
        kind,
        name,
        description,
        size: [780., 660.],
        group: StoreGroup::Castles,
    }
}
fn page(kind: &str) -> Option<Page> {
    match kind {
        "sync.castle" => Some(Page::Directory),
        "sync.access" => Some(Page::Access),
        "sync.transfers" => Some(Page::Transfers),
        "sync.location" => Some(Page::Location),
        "sync.organs" => Some(Page::Organs),
        _ => None,
    }
}
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |kind| page(kind).is_some(),
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "sync.seeded",
    seed_ops: |pid, _| {
        vec![SceneOp::Setting {
            pid,
            key: "sync.seeded".into(),
            value: Some(Value::Bool(true)),
        }]
    },
};
fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    saved: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    let Some(page) = page(kind) else { return false };
    let kept = w.kept_scope(item);
    let panel = w.within(kept, |w| ui::Panel::new(w, item, page));
    panel.open_sources.set(saved.iter().any(|(key, value)| {
        &**key == OPEN_SOURCES && matches!(value, Value::Bool(true))
    }));
    if let Some(host) = saved.iter().find_map(|(k, v)| match v {
        Value::Text(t) if &**k == SHARED_HOST => Some(t.to_string()),
        _ => None,
    }) {
        *panel.shared_host.borrow_mut() = Some(host);
    }
    if page == Page::Transfers {
        let setting = |name: &str| {
            saved.iter().find_map(|(k, v)| match v {
                Value::Text(t) if &**k == name => Some(&**t),
                _ => None,
            })
        };
        let initial = setting("transfer.workspace")
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let shared = setting("transfer.discussion").and_then(|s| {
            nucleus::simulation::sharing::Shared::parse(s)
                .filter(|v| Some(v.transfer.as_str()) == setting("transfer.selected"))
                .map(|_| s.to_owned())
        });
        let mut initial: ui::transfer::Kept = initial;
        if let Some(uid) = setting("transfer.selected") {
            initial.selected = uid.to_owned();
        }
        if initial
            .form
            .get("step")
            .and_then(serde_json::Value::as_u64)
            .is_none()
            || serde_json::from_value::<lince_presentation_models::transfers::Form>(
                initial.form.clone(),
            )
            .ok()
            .is_none_or(|f| !f.valid())
        {
            initial.form = serde_json::Value::Null;
        }
        w.set(panel.transfer, initial);
        w.set(panel.discussion, shared);
        let keep = panel.clone();
        crate::saving::watch(
            w,
            item,
            pid,
            saved,
            Rc::new(move |w, _| {
                let state = w.get(keep.transfer);
                let shared = w.get(keep.discussion);
                let mut settings = vec![(
                    "transfer.workspace".into(),
                    Value::Text(serde_json::to_string(&state).unwrap_or_default().into()),
                )];
                if let Some(body) = shared
                    && let Some(parsed) = nucleus::simulation::sharing::Shared::parse(&body)
                {
                    settings.push((
                        "transfer.selected".into(),
                        Value::Text(parsed.transfer.into()),
                    ));
                    settings.push(("transfer.discussion".into(), Value::Text(body.into())));
                }
                settings
            }),
        );
    }
    w.add_item(item, title, panel.builder(kind == SYNC.kind));
    true
}
struct Pending {
    source: Option<Arc<str>>,
    id: MutationId,
    issued: Instant,
    request: ui::Request,
}
static PENDING: LazyLock<Mutex<HashMap<String, Pending>>> = LazyLock::new(Default::default);
const PREFIX: &str = "sync.private ";
pub(crate) fn take(
    spec: &str,
    id: MutationId,
    source: Option<&Arc<str>>,
) -> Option<Result<ui::Request, String>> {
    let key = spec.strip_prefix(PREFIX)?;
    Some((|| {
        let mut jobs = PENDING
            .lock()
            .map_err(|_| "Sharing request queue unavailable")?;
        let valid = jobs.get(key).is_some_and(|j| {
            j.id == id
                && j.source.as_ref() == source
                && j.issued.elapsed() < Duration::from_secs(60)
        });
        if !valid {
            return Err("Sharing request expired or belongs to another Cell".into());
        }
        Ok(jobs.remove(key).ok_or("Sharing request expired")?.request)
    })())
}
#[derive(Clone)]
pub struct Backup {
    pending: Arc<Mutex<Option<BackupRequest>>>,
    exchange: Arc<Mutex<Option<cell::module_transfer::Request>>>,
    installed: bool,
    end: mpsc::Sender<()>,
}
impl Backup {
    pub fn new(end: mpsc::Sender<()>) -> Self {
        Self {
            pending: Default::default(),
            installed: false,
            exchange: Default::default(),
            end,
        }
    }
    pub(crate) fn in_product(mut self, installed: bool) -> Self {
        self.installed = installed;
        self
    }
    pub(crate) fn take_exchange(&self) -> Option<cell::module_transfer::Request> {
        self.exchange.lock().ok()?.take()
    }
    pub(crate) fn request_exchange(&self, w:&mut World, item:ItemId, request:cell::module_transfer::Request)->Result<(),String>{
        if !self.installed || w.cell_source(item).is_some() {
            return Err("Use the local owner’s installed window for a hardware exchange".into());
        }
        if !crate::insight::work_saved(w) {
            return Err("Finish editing and wait for pending saves".into());
        }
        let backup=self.pending.lock().map_err(|_|"Backup unavailable")?;
        let mut slot=self.exchange.lock().map_err(|_|"Exchange unavailable")?;
        if backup.is_some() || slot.is_some(){return Err("An offline operation is already pending".into());}
        *slot=Some(request);
        if self.end.send(()).is_err() {
            slot.take();
            return Err("Window already stopped".into());
        }
        Ok(())
    }
    pub fn take(&self) -> Option<BackupRequest> {
        self.pending.lock().ok()?.take()
    }
}
struct Canvas(String);

pub(crate) fn pin_canvas(w: &mut World, home: Pid) {
    w.set_ext(Rc::new(Canvas(crate::canvas_host::uid("canvas", home))));
}

pub(crate) fn expected(w: &World, selection: bool) -> Result<ui::workspace::Expectation, String> {
    let pid = crate::workspace::active(w).ok_or("Open a workspace before sharing.")?;
    if crate::workspace::temporary::is(w, pid) || crate::lesson::temporary_workspace(w, pid) {
        return Err("Keep the temporary workspace before sharing it.".into());
    }
    let workspace = crate::workspace::canvas_id(w, pid).ok_or("The workspace closed.")?;
    let canvas = w.ext::<Canvas>().ok_or("No local canvas.")?.0.clone();
    let mut selected = std::collections::BTreeSet::new();
    if selection {
        let placing = w.ext::<crate::store::Placing>().ok_or("The workspace closed.")?;
        let model = placing.workspace.model();
        if !w.peek(model.selection_windows).unwrap_or_default().is_empty() {
            return Err("Deselect program windows before sharing.".into());
        }
        for item in w.peek(model.selection).unwrap_or_default() {
            let pid = w.ext::<crate::areas::Placed>()
                .and_then(|placed| placed.pid_of(item))
                .ok_or("Choose saved placements before sharing.")?;
            let id = crate::canvas_host::inspector::placement(w, item, pid)
                .ok_or("The selection changed. Select the items again.")?;
            if !selected.insert(id) {
                return Err("The selected placements have duplicate identities.".into());
            }
        }
    }
    Ok(ui::workspace::Expectation { workspace, canvas, selected })
}

pub fn install(
    w: &mut World,
    backup: Backup,
    session: bool,
    grants: crate::carry::GrantsSlot,
    uids: Arc<Mutex<crate::adapter::rows::Interner>>,
) {
    if !session {
        w.set_ext(Rc::new(ui::directory::WorkspaceControls(
            crate::workspace::config::controls,
        )));
    }
    if !session && backup.installed {
        w.set_ext(Rc::new(backup.clone()));
    }
    w.set_ext(Rc::new(lince_component_hosts::LocationControls(Rc::new(
        move |w, parent, record| {
            let Some(uid) = uids.lock().ok().and_then(|i| i.uid(record).cloned()) else {
                return;
            };
            let open = w.signal(false);
            ui::button(w, parent, "Location controls", move |w| {
                let next = !w.get(open);
                w.set(open, next);
            });
            w.effect(move |w| {
                if w.get(open) {
                    let item = w.rows.item[parent as usize];
                    let p = ui::Panel::new(w, item, Page::Location);
                    ui::location::record_panel(&p, w, parent, &uid, "", "");
                    let status = p.status;
                    lince_controls::look::status(w, parent, "Location status", move |w| {
                        w.get(status)
                    });
                }
            });
        },
    ))));
    w.set_ext(Rc::new(ui::transfer_policy::KarmaDraft(Rc::new(
        |w, draft| {
            let placement = crate::adding::new_placement(
                lince_scene::Content::Native {
                    kind: crate::life::KARMA.into(),
                },
                [32., 32.],
                [720., 640.],
                "Karma Castle",
            );
            let settings = vec![(
                crate::life::key::KARMA_DRAFTS.into(),
                Value::Text(draft.to_string().into()),
            )];
            crate::store::add(
                w,
                vec![crate::adding::NewItem {
                    placement,
                    area: None,
                    settings,
                }],
            );
        },
    ))));
    w.set_ext(Rc::new(ui::transfer::OpenTrust(Rc::new(|w| {
        crate::store::add_item(w, crate::trust::CASTLE);
    }))));
    w.set_ext(Rc::new(ui::workspace::ManageAccounts(Rc::new(|w,organ|{
        crate::store::add_item(w,if organ{ORGAN.kind}else{ACCESS.kind});
    }))));
    w.set_ext(Rc::new(ui::workspace::OpenSharedWorkspaces(Rc::new(
        |w, host| {
            let placement = crate::adding::new_placement(
                lince_scene::Content::Native {
                    kind: SYNC.kind.into(),
                },
                [0., 0.],
                SYNC.size,
                SYNC.name,
            );
            crate::store::add(
                w,
                vec![crate::adding::NewItem {
                    placement,
                    area: None,
                    settings: vec![(SHARED_HOST.into(), Value::Text(host.into()))],
                }],
            );
        },
    ))));
    w.set_ext(Rc::new(ui::organ::LocalSettings(Rc::new(
        |w, item, parent| {
            let panel = lince_spaces::configuration::Panel::new(w, item);
            (panel.organ_settings())(w, item, parent);
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::RemoteProtein(Rc::new(
        ui::remote::mount,
    ))));
    w.set_ext(Rc::new(ui::Uid(Rc::new(|| nucleus::new_uid("r")))));
    w.set_ext(Rc::new(lince_component_hosts::SimulationDiscussion(
        Rc::new(|w, record, body| {
            let Some(shared) = nucleus::simulation::sharing::Shared::parse(&body) else {
                return;
            };
            if shared.transfer != record {
                return;
            }
            let placement = crate::adding::new_placement(
                lince_scene::Content::Native {
                    kind: TRANSFERS.kind.into(),
                },
                [32., 32.],
                TRANSFERS.size,
                TRANSFERS.name,
            );
            let settings = vec![
                ("transfer.selected".into(), Value::Text(record.into())),
                ("transfer.discussion".into(), Value::Text(body.into())),
            ];
            crate::store::add(
                w,
                vec![crate::adding::NewItem {
                    placement,
                    area: None,
                    settings,
                }],
            );
        }),
    )));
    w.set_ext(Rc::new(ui::Host(Rc::new(|w, item, mut request| {
        match &mut request {
            ui::Request::Workspace(ui::workspace::Command::Capture {
                expected: guard, selected_only, ..
            }) => *guard = Some(expected(w, *selected_only)?),
            ui::Request::Workspace(ui::workspace::Command::CompareSelection {
                expected: guard, ..
            }) => *guard = Some(expected(w, true)?),
            _ => (),
        }
        let mut jobs = PENDING
            .lock()
            .map_err(|_| "Sharing request queue unavailable")?;
        jobs.retain(|_, j| j.issued.elapsed() < Duration::from_secs(60));
        if jobs.len() >= 256 {
            return Err("Too many pending sharing requests".into());
        }
        let key = nucleus::new_uid("sync-job");
        let source = w.cell_source(item).cloned();
        let id = w.run(Some(item), None, &format!("{PREFIX}{key}"));
        jobs.insert(
            key.clone(),
            Pending {
                id,
                source,
                issued: Instant::now(),
                request,
            },
        );
        drop(jobs);
        w.on_run_end(id, move |_, _| {
            if let Ok(mut jobs) = PENDING.lock() {
                jobs.remove(&key);
            }
        });
        Ok(id)
    }))));
    w.set_ext(Rc::new(lince_component_hosts::SyncControls(Rc::new(
        |w, parent| {
            let item = w.rows.item[parent as usize];
            let panel = ui::Panel::new(w, item, Page::Directory);
            panel.mount(w, parent, true);
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::OwnerBackup(Rc::new(
        move |w, parent| {
            let item = w.rows.item[parent as usize];
            ui::backup::overview(w, parent);
            if session || w.cell_source(item).is_some() {
                ui::note(
                    w,
                    parent,
                    "Owner backup is available in the owner's windowed Cell.",
                );
                return;
            }
            let backup = backup.clone();
            let grants = grants.clone();
            ui::backup::mount(w, parent, move |w, key, pass| {
                if w.cell_source(item).is_some() {
                    return Err("Owner backup requires the primary Cell".into());
                }
                if !crate::insight::work_saved(w) {
                    return Err("Finish editing and wait for pending changes to save".into());
                }
                let token = key
                    .strip_prefix("file:")
                    .and_then(engine::file_grants::GrantToken::parse)
                    .ok_or("Choose a new archive")?;
                let g = grants
                    .get()
                    .and_then(|g| g.grant(token))
                    .ok_or("Choose the destination again")?;
                if g.scope != engine::file_grants::Scope::File
                    || g.mode != engine::file_grants::Mode::Create
                {
                    return Err("Choose a new archive file".into());
                }
                let request = BackupRequest {
                    destination: g.path,
                    passphrase: Passphrase::new(pass).map_err(|e| e.to_string())?,
                };
                let mut slot = backup
                    .pending
                    .lock()
                    .map_err(|_| "Backup coordinator unavailable")?;
                if slot.is_some() || backup.exchange.lock().map_err(|_|"Exchange unavailable")?.is_some() {
                    return Err("An offline operation is already pending".into());
                }
                *slot = Some(request);
                if backup.end.send(()).is_err() {
                    slot.take();
                    return Err("Session has closed".into());
                }
                Ok(())
            });
        },
    ))));
    if let Ok(note) = std::env::var("LINCE_OWNER_BACKUP_OUTCOME")
        && let Some((pid, note)) = note.split_once(' ')
        && pid.parse::<u32>() == Ok(std::process::id())
    {
        w.notices.push(note.into());
    }
}
pub fn capture_and_reopen(base: &Path, request: BackupRequest) -> std::io::Error {
    let result = match cell::owner_backup::capture_stopped(base, request) {
        Ok(_) => "Encrypted owner backup saved".to_owned(),
        Err(e) => format!("Owner backup failed: {e}"),
    };
    match std::env::current_exe() {
        Ok(program) => crate::product::replace_process(
            std::process::Command::new(program)
                .args(std::env::args_os().skip(1))
                .env(
                    "LINCE_OWNER_BACKUP_OUTCOME",
                    format!("{} {result}", std::process::id()),
                ),
        ),
        Err(e) => e,
    }
}
