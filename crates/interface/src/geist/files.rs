//! File operations use the root of an installed Explorer. Neither the native
//! file token nor its absolute path appears in a binding or receipt.
use super::*;
use engine::file_grants::FileGrants;
use lince_files::runs::{FileOp, OpDone, Ticket, place};

#[derive(schemars::JsonSchema, serde::Deserialize)]
#[serde(tag="op", rename_all="kebab-case", deny_unknown_fields)]
enum Operation {
    NewFile { #[serde(default)] dir: String, name: String },
    NewFolder { #[serde(default)] dir: String, name: String },
    Move { entry: String, to: String },
    Trash { entry: String },
    Restore { original: String, stored: String },
}

pub(super) fn describe() -> Value {
    json!(schemars::schema_for!(Operation))
}

fn root_key(source: &str) -> Result<String, String> {
    nucleus::json::sha256_hex(&("explorer.folder/1",source)).map_err(|e| e.to_string())
}

fn roots(w: &World, id: ItemId) -> Vec<lince_files::explorer::Root> {
    match w.ext::<crate::files::Installed>().and_then(|i| i.files.settings(w, id)) {
        Some(lince_files::Kind::Explorer(v)) => v.roots,
        _ => vec![],
    }
}

pub(super) fn discover(w: &World, id: ItemId) -> Result<Vec<Value>, String> {
    roots(w,id).into_iter().map(|r| {
        Ok(json!({"name":r.name.as_ref(),"part":[root_key(&r.source)?]}))
    }).collect()
}

pub(super) fn handles(intent: &Intent) -> bool {
    matches!(intent, Intent::Check(call) | Intent::Apply{call,..} if call.member.starts_with("files/"))
}

fn valid_relative(text: &str) -> bool {
    place::valid_rel(text) && !text.contains(['\\',':']) && !text.chars().any(char::is_control)
        && !text.split('/').any(|p| p == ".lince-trash")
}

pub(super) fn operation(w: &World, call: &Call) -> Result<FileOp, String> {
    if call.owner != "desktop" || call.version != 1 || w.pressed.is_some() || w.gated() || w.has_live_modal() {
        return Err("Finish the current interaction and check the Explorer again".into());
    }
    let mut args = call.args.clone();
    let args_map = args.as_object_mut().ok_or("Supply relative file names")?;
    let member = call.member.strip_prefix("files/").ok_or("Choose a file operation")?;
    if args_map.insert("op".into(), json!(member)).is_some() {
        return Err("The operation is fixed by the member".into());
    }
    let op: Operation = serde_json::from_value(args).map_err(|e| e.to_string())?;
    let choices = roots(w,item(w,&call.subject)?);
    let resolve = |key: &str| -> Result<Arc<str>,String> {
        let mut sources = choices.iter().filter(|r| root_key(&r.source).is_ok_and(|v| v == key));
        let source = sources.next().ok_or("Folder withdrawn from this Explorer")?.source.clone();
        if sources.next().is_some() || !place::is_place(&source) || !place::rel_of(&source).is_empty() {
            return Err("Choose a unique granted folder".into());
        }
        Ok(source)
    };
    let (root, target) = match call.part.as_slice() {
        [one] => (resolve(one)?, None),
        [one,two] if matches!(op, Operation::Move{..}) => (resolve(one)?, Some(resolve(two)?)),
        _ => return Err("Choose one Explorer folder, and optionally a second for a move".into()),
    };
    let path = |folder: &str, name: &str| {
        if !valid_relative(name) { return Err("Use a path within the selected folder"); }
        Ok(place::join(folder,name))
    };
    let directory = matches!(op, Operation::NewFolder { .. });
    Ok(match op {
        Operation::NewFile { dir, name } | Operation::NewFolder { dir, name } => {
            if !place::valid_name(&name) || !valid_relative(&name) {
                return Err("Use one file or folder name".into());
            }
            let dir = if dir.is_empty() { root } else { path(&root,&dir)? };
            if directory { FileOp::NewFolder { dir, name:name.into() } }
            else { FileOp::NewFile { dir, name:name.into() } }
        }
        Operation::Move { entry, to } => FileOp::Move {
            entry:path(&root,&entry)?, to:path(target.as_ref().unwrap_or(&root),&to)?,
        },
        Operation::Trash { entry } => FileOp::Trash { entry:path(&root,&entry)? },
        Operation::Restore { original, stored } => {
            if !valid_relative(&original) || !place::valid_rel(&stored)
                || !stored.starts_with(".lince-trash/") || stored.contains(['\\',':']) {
                return Err("Use a deletion receipt from the selected Explorer".into());
            }
            FileOp::Restore { ticket:Ticket { root, original:original.into(), stored:stored.into() } }
        }
    })
}

fn receipt(done: OpDone) -> Value {
    match done {
        OpDone::Created{place} => json!({"created":place::rel_of(&place)}),
        OpDone::Moved{from,to} => json!({"from":place::rel_of(&from),"to":place::rel_of(&to)}),
        OpDone::Trashed{ticket} => json!({"restore":{"original":ticket.original.as_ref(),
            "stored":ticket.stored.as_ref()}}),
        OpDone::Restored{place} => json!({"restored":place::rel_of(&place)}),
    }
}

pub(super) fn invoke(grants:&FileGrants, intent:Intent, op:FileOp, cancelled:impl Fn() -> bool)
    -> Result<Value,String> {
    let call = match &intent {
        Intent::Check(call) | Intent::Apply { call, .. } => call,
        _ => return Err("Choose a reviewed file change".into()),
    };
    let (plan, identities) = crate::adapter::files::prepare_change(grants,op)?.reviewed()?;
    let current = json!(nucleus::json::sha256_hex(&(call,identities)).map_err(|e| e.to_string())?);
    if let Intent::Apply { ticket, guard, expires_at_ms,.. } = intent {
        if guard != current { return Err("The selected entry or destination changed".into()); }
        if cancelled() || nucleus::execution::now().timestamp_millis() >= expires_at_ms {
            return Err("The file request was cancelled or expired".into());
        }
        return Ok(json!({"ticket":ticket,"owner":"desktop","outcome":receipt(plan.commit()?)}));
    }
    Ok(json!({"guard":current,"review":true}))
}

#[derive(Clone)]
pub(super) struct Service {
    grants: FileGrants,
    // A cancelled receiver does not return capacity until its worker exits.
    slots: Arc<tokio::sync::Semaphore>,
}

impl Service {
    pub(super) fn new(grants: FileGrants) -> Self {
        Self { grants, slots:Arc::new(tokio::sync::Semaphore::new(4)) }
    }

    pub(super) async fn run(&self, poster: &Poster, intent: Intent) -> Result<Value,String> {
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| "File changes are busy")?;
        let runtime = tokio::runtime::Handle::current();
        let grants = self.grants.clone();
        let (tx,rx) = tokio::sync::oneshot::channel();
        poster.post(move |w| {
            if tx.is_closed() { return; }
            let result = match &intent {
                Intent::Check(call) | Intent::Apply{call,..} => operation(w,call),
                _ => Err("Choose a file operation".into()),
            };
            match result {
                Err(why) => { let _ = tx.send(Err(why)); }
                Ok(op) => {
                    runtime.spawn_blocking(move || {
                        let _slot = slot;
                        let answer = invoke(&grants,intent,op,||tx.is_closed());
                        let _ = tx.send(answer);
                    });
                }
            }
        });
        tokio::time::timeout(Duration::from_secs(5),rx).await
            .map_err(|_| "File request expired")?.map_err(|_| "Explorer closed")?
    }
}
