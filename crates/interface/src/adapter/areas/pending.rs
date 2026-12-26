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

#[derive(serde::Serialize, serde::Deserialize)]
struct Held {
    request: String,
    digest: String,
    placement: String,
    layout: String,
}

fn witness(scene: &Scene, pid: Pid) -> Option<String> {
    let p = scene.placements.get(&pid)?;
    let mut hash = blake3::Hasher::new();
    hash.update(format!("{:?}", (p.workspace, &p.content, p.pos, p.pin)).as_bytes());
    for key in [crate::records::UID, crate::item_properties::KEY] {
        hash.update(format!("{:?}", scene.settings.get(&(pid, key.into()))).as_bytes());
    }
    for (&area, shape) in &scene.areas {
        let a = scene.placements.get(&area)?;
        if a.workspace == p.workspace {
            let rules = scene
                .settings_of(area)
                .filter(|(k, _)| k.starts_with("area."))
                .collect::<Vec<_>>();
            hash.update(
                format!(
                    "{:?}",
                    (shape, a.pos, a.natural, a.orientation, a.pin, rules)
                )
                .as_bytes(),
            );
        }
    }
    Some(hash.finalize().to_hex().to_string())
}

fn held(scene: &Scene, key: &str) -> Option<Held> {
    let Value::Text(text) = scene.settings.get(&(Pid::NIL, key.into()))? else {
        return None;
    };
    serde_json::from_str(text).ok()
}

pub(crate) fn pending_layout(
    scene: &Scene,
    pid: Pid,
    row: u32,
    record: u64,
    review: &lince_wire::dynamics::CrossingReview,
) -> Result<SceneOp, String> {
    let key = layout(row, record);
    if scene
        .settings
        .contains_key(&(Pid::NIL, key.as_str().into()))
    {
        return Err("The previous Area crossing still awaits confirmation.".into());
    }
    let value = serde_json::to_string(&Held {
        request: review.id().into(),
        digest: review
            .digest()
            .ok_or("An Area crossing needs a preview.")?
            .into(),
        placement: pid.0.to_string(),
        layout: witness(scene, pid).ok_or("The Record or Area disappeared.")?,
    })
    .map_err(|e| e.to_string())?;
    Ok(marker(&key, Some(&value)))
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
    receive(sender, rx)
}

fn receive<T>(sender: &mut Sender, rx: mpsc::Receiver<T>) -> Result<T, Arc<str>> {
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
        crossing: Option<(u32, u64, lince_wire::dynamics::CrossingReview)>,
        preview: &TransitionPreview,
    ) -> Result<String, Arc<str>> {
        let digest = super::digest(preview)?;
        self.with(move |sender| {
            let mut ops = Vec::new();
            let mut live = None;
            let mut version = None;
            let id = if let Some((row, record, review)) = crossing {
                let key = layout(row, record);
                let answer = sender.read_version();
                let (stamp, scene) = receive(sender, answer)?;
                let entry =
                    held(&scene, &key).ok_or("The reviewed layout is no longer pending.")?;
                let pid = Pid(entry
                    .placement
                    .parse()
                    .map_err(|_| "Invalid pending placement.")?);
                if entry.request != review.id()
                    || entry.digest != digest
                    || review.digest() != Some(digest.as_str())
                    || !review.valid()
                    || witness(&scene, pid) != Some(entry.layout)
                {
                    return Err(
                        "The approved Area crossing changed. Check the layout and Record.".into(),
                    );
                }
                ops.push(marker(&key, None));
                version = Some(stamp);
                live = Some(review);
                entry.request
            } else {
                nucleus::new_uid("area")
            };
            let key = format!("{EFFECT}{id}");
            ops.push(marker(&key, Some(&digest)));
            let batch = Batch { group: 0, ops };
            if let Some(version) = version {
                let answer = sender.commit(
                    version,
                    Box::new(move || live.is_some_and(|r| r.valid())),
                    batch,
                );
                receive(sender, answer)?.map_err(Arc::<str>::from)?;
            } else {
                sender.push(batch);
            }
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

    pub(crate) async fn released(&self, row: u32, record: u64, request: String) {
        let key = layout(row, record);
        let lookup = key.clone();
        match self
            .with(move |sender| {
                read(sender, move |scene| {
                    held(scene, &lookup).is_some_and(|h| h.request == request)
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
