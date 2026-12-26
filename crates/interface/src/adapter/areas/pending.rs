use engine::{Engine, area_transition::TransitionPreview};
use lince_journal::Sender;
use lince_scene::{Batch, Pid, Scene, SceneOp, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

const LAYOUT: &str = "workspace.pending-crossing.";
const EFFECT: &str = "workspace.pending-area.";
const TIMEOUT: Duration = Duration::from_secs(2);

fn layout(row: u32, record: u64) -> String {
    format!("{LAYOUT}{row}-{record}")
}

fn marker(key: &str, value: Option<&str>) -> SceneOp {
    SceneOp::Setting {
        pid: Pid::NIL,
        key: key.into(),
        value: value.map(|s| Value::Text(s.into())),
    }
}

pub(crate) fn pending_layout(
    scene: &Scene,
    ops: &[SceneOp],
    request: &str,
    moved: &[(Pid, u32, u64)],
) -> Result<Vec<SceneOp>, String> {
    if moved.is_empty() || ops.is_empty() {
        return Ok(Vec::new());
    }
    let mut pending = Vec::new();
    let armed = scene
        .areas
        .values()
        .filter(|a| {
            a.enabled
                && !matches!(
                    scene
                        .settings
                        .get(&(a.pid, crate::areas::CHANGES_OFF.into())),
                    Some(Value::Bool(true))
                )
                && [crate::areas::ENTER, crate::areas::LEAVE]
                    .iter()
                    .any(|&k| scene.settings.contains_key(&(a.pid, k.into())))
        })
        .filter_map(|a| scene.placements.get(&a.pid).map(|p| p.workspace))
        .collect::<std::collections::BTreeSet<_>>();
    for &(pid, row, record) in moved {
        let p = scene
            .placements
            .get(&pid)
            .ok_or("Moved Record is no longer present.")?;
        if !armed.contains(&p.workspace)
            || !ops
                .iter()
                .any(|op| matches!(op, SceneOp::SetPlacement {pid: id, ..} if *id==pid))
        {
            continue;
        }
        let key = layout(row, record);
        if scene
            .settings
            .contains_key(&(Pid::NIL, key.as_str().into()))
        {
            return Err("The previous Area crossing still awaits confirmation.".into());
        }
        let id = format!("area_{request}_{row}_{record}");
        pending.push(marker(&key, Some(&id)));
    }
    Ok(pending)
}

pub(crate) struct Pending(Arc<Mutex<Sender>>);

fn read<T: Send + 'static>(
    sender: &mut Sender,
    f: impl FnOnce(&Scene) -> T + Send + 'static,
) -> Result<T, Arc<str>> {
    let (tx, rx) = mpsc::sync_channel(1);
    sender.query(Box::new(move |s| {
        let _ = tx.send(f(s));
    }));
    let deadline = std::time::Instant::now() + TIMEOUT;
    while !sender.pump() {
        if std::time::Instant::now() >= deadline {
            return Err("Area journal unavailable.".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    rx.recv_timeout(TIMEOUT)
        .map_err(|_| Arc::<str>::from("Area journal timed out."))
}

fn notice(message: &str) {
    utils::diagnostics::Diagnostics::global().report("Workspace Areas", message);
}

impl Pending {
    pub(in crate::adapter) fn new(sender: Sender) -> Self {
        Self(Arc::new(Mutex::new(sender)))
    }

    async fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Sender) -> Result<T, Arc<str>> + Send + 'static,
    ) -> Result<T, Arc<str>> {
        let writer = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut sender = writer
                .lock()
                .map_err(|_| Arc::<str>::from("Area journal unavailable."))?;
            f(&mut sender)
        })
        .await
        .map_err(|_| Arc::<str>::from("Area journal interrupted."))?
    }

    pub(super) async fn prepare(
        &self,
        crossing: Option<(u32, u64)>,
        preview: &TransitionPreview,
    ) -> Result<String, Arc<str>> {
        let payload =
            serde_json::to_vec(preview).map_err(|_| Arc::<str>::from("Invalid Area preview."))?;
        let digest = nucleus::fact::sha256_hex(&payload);
        self.with(move |sender| {
            let linked = if let Some((row, record)) = crossing {
                let key = layout(row, record);
                read(sender, move |scene| {
                    match scene.settings.get(&(Pid::NIL, key.as_str().into())) {
                        Some(Value::Text(id)) => Some((key, id.to_string())),
                        _ => None,
                    }
                })?
            } else {
                None
            };
            let mut ops = Vec::new();
            let id = if let Some((key, id)) = linked {
                ops.push(marker(&key, None));
                id
            } else {
                nucleus::new_uid("area")
            };
            let key = format!("{EFFECT}{id}");
            ops.push(marker(&key, Some(&digest)));
            sender.push(Batch { group: 0, ops });
            sender
                .flush_blocking(TIMEOUT)
                .map_err(|_| Arc::<str>::from("Area journal acknowledgement failed."))?;
            if !read(sender, move |scene| {
                scene.settings.get(&(Pid::NIL, key.into())) == Some(&Value::Text(digest.into()))
            })? {
                return Err("Could not save the pending Area change.".into());
            }
            Ok(id)
        })
        .await
    }

    async fn clear(&self, keys: Vec<String>) -> Result<(), Arc<str>> {
        if keys.is_empty() {
            return Ok(());
        }
        self.with(move |sender| {
            sender.push(Batch {
                group: 0,
                ops: keys.iter().map(|k| marker(k, None)).collect(),
            });
            sender
                .flush_blocking(TIMEOUT)
                .map_err(|_| Arc::<str>::from("Area completion was not saved."))
        })
        .await
    }

    pub(super) async fn finish(&self, id: &str) {
        if let Err(e) = self.clear(vec![format!("{EFFECT}{id}")]).await {
            notice(&e);
        }
    }

    pub(crate) async fn released(&self, row: u32, record: u64) {
        let key = layout(row, record);
        let lookup = key.clone();
        match self
            .with(move |sender| {
                read(sender, move |scene| {
                    scene.settings.contains_key(&(Pid::NIL, lookup.into()))
                })
            })
            .await
        {
            Ok(false) => (),
            Ok(true) => {
                if let Err(e) = self.clear(vec![key]).await {
                    notice(&e);
                }
            }
            Err(e) => notice(&e),
        }
    }

    async fn list(&self) -> Result<BTreeMap<String, String>, Arc<str>> {
        self.with(|sender| {
            read(sender, |scene| {
                scene
                    .settings_of(Pid::NIL)
                    .filter_map(|(k, v)| match v {
                        Value::Text(value) if k.starts_with(EFFECT) || k.starts_with(LAYOUT) => {
                            Some((k.to_string(), value.to_string()))
                        }
                        _ => None,
                    })
                    .collect()
            })
        })
        .await
    }

    pub(crate) async fn reconcile(&self, engine: &Engine) {
        let markers = match self.list().await {
            Ok(m) => m,
            Err(e) => return notice(&e),
        };
        let mut settled = Vec::new();
        let mut interrupted = 0;
        for (key, value) in markers {
            if let Some(id) = key.strip_prefix(EFFECT) {
                match engine.local_area_recorded(id, &value).await {
                    Ok(true) => (),
                    Ok(false) => interrupted += 1,
                    Err(_) => {
                        notice(
                            "An Area receipt could not be checked. Check the Record before moving it again.",
                        );
                        continue;
                    }
                }
            } else {
                interrupted += 1;
            }
            settled.push(key);
        }
        if interrupted != 0 {
            notice(
                "Recovered the layout after an interrupted Area crossing. Check the Record and arm the Area again if needed. No changes were replayed.",
            );
        }
        if let Err(e) = self.clear(settled).await {
            notice(&e);
        }
    }
}

#[cfg(test)]
mod tests;
