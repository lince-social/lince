use std::sync::Arc;

use lince_insight::actions::{Control, InsightAction};
use lince_insight::queries::{self, Availability, Info, InsightQuery, Line, Phase, SyncSummary};
use nucleus::sync::{Destination, Direction, Instance, Outcome};
use serde_json::{Value as J, json};

use super::runs::{Run, RunCtx, Work};
use crate::bus::{MutationId, MutationOk, Reply, SubId};
use lince_insight::runs::{InsightRun, RecordState, RemotePreview, SourceAnswer, SourceCommand};

pub struct Information {
    state: Option<tokio::sync::watch::Receiver<cell::information::Information>>,
    _alive: tokio::sync::oneshot::Sender<()>,
}

impl super::computed::Query for Information {
    fn concerns(&self, event: &super::computed::Event<'_>, _rows: Option<&[J]>) -> bool {
        matches!(event, super::computed::Event::Notices)
    }

    fn rows<'a>(&'a self, _engine: &'a engine::Engine) -> super::computed::Rows<'a> {
        let info = self
            .state
            .as_ref()
            .map(|s| info(&s.borrow()))
            .unwrap_or_default();
        Box::pin(async move {
            Ok(vec![row(
                "insight:information",
                queries::INFORMATION,
                info.to_json(),
            )])
        })
    }
}

pub struct Sync {
    pages: u32,
}

impl super::computed::Query for Sync {
    fn concerns(&self, event: &super::computed::Event<'_>, _rows: Option<&[J]>) -> bool {
        matches!(event, super::computed::Event::Sync(_))
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> super::computed::Rows<'a> {
        Box::pin(sync_rows(engine, self.pages))
    }
}

fn row(uid: &str, kind: &str, data: J) -> J {
    json!({ "uid": uid, "insight_kind": kind, "insight_data": data.to_string() })
}

pub(crate) fn info(i: &cell::information::Information) -> Info {
    use cell::information::{Availability as A, UpdatePhase as P};
    let text = |s: &str| Arc::<str>::from(s);
    Info {
        connected: true,
        version: text(&i.version),
        revision: text(&i.revision),
        address: i.address.as_deref().map(text),
        directory: text(&i.directory.display().to_string()),
        executable: text(&i.executable.display().to_string()),
        last_updated: i.last_updated.as_deref().map(text),
        last_checked: i.last_checked.as_deref().map(text),
        automatic: i.automatic,
        server: i.server,
        checks_enabled: i.checks_enabled,
        phase: match i.phase {
            P::Idle => Phase::Idle,
            P::Checking => Phase::Checking,
            P::Downloading => Phase::Downloading,
            P::ReadyToRestart => Phase::Installed,
        },
        availability: i.update.as_ref().map(|u| match u.availability {
            A::Unstamped => Availability::Unstamped,
            A::UpToDate => Availability::UpToDate,
            A::Available => Availability::Available,
        }),
        new_version: i
            .update
            .as_ref()
            .map(|u| text(&u.version))
            .unwrap_or_default(),
        new_revision: i
            .update
            .as_ref()
            .map(|u| text(&u.revision))
            .unwrap_or_default(),
        can_apply: i.update.as_ref().is_some_and(|u| u.can_self_apply),
        note: text(i.update.as_ref().map_or(&i.note, |u| &u.self_apply_note)),
        error: i.error.as_deref().map(text),
    }
}

fn destination(instance: &Instance) -> String {
    match &instance.destination {
        Destination::Directory { path, .. } => format!("Files: {path}"),
        Destination::Organ { uid } => format!("Organ: {uid}"),
        Destination::Interface { .. } => "Interface".into(),
        Destination::Plugin { provider, .. } => format!("Plugin: {provider}"),
    }
}

fn outcome(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Applied => "Applied",
        Outcome::Delivered => "Delivered",
        Outcome::Refreshed => "Refreshed",
        Outcome::Pending => "Waiting",
        Outcome::Conflict => "Needs attention",
        Outcome::Failed => "Failed",
    }
}

fn direction(direction: Direction) -> &'static str {
    match direction {
        Direction::Incoming => "Incoming",
        Direction::Outgoing => "Outgoing",
        Direction::Both => "Both ways",
    }
}

fn also(part: Option<&String>) -> String {
    part.map(|p| format!(" · {p}")).unwrap_or_default()
}

async fn sync_rows(engine: &engine::Engine, pages: u32) -> Result<Vec<J>, String> {
    let failed = |e: engine::EngineError| e.to_string();
    let mut overview = engine.sync_overview(None).await.map_err(failed)?;
    let page = queries::PAGE as usize;
    let mut more = overview.history.len() >= page;
    for _ in 1..pages {
        let Some(before) = overview.history.last().map(|c| c.seq).filter(|_| more) else {
            break;
        };
        let older = engine
            .sync_overview(Some(before))
            .await
            .map_err(failed)?
            .history;
        more = older.len() >= page;
        overview.history.extend(older);
    }
    let buffered: u64 = overview.queues.iter().map(|q| q.outgoing).sum();
    let summary = SyncSummary {
        running: overview.active.len() as u64,
        outgoing: overview.outgoing,
        incoming: overview.incoming,
        held: overview.held,
        seconds: overview.retention.seconds,
        entries: u64::from(overview.retention.max_entries),
        enabled: overview.retention.enabled,
        history_error: overview.history_error.as_deref().map(Arc::from),
        more_pending: (overview.pending.len() as u64)
            < overview.outgoing.saturating_sub(buffered) + overview.held,
        more_history: more,
    };
    let mut rows = vec![row(
        "insight:sync:summary",
        queries::SUMMARY,
        summary.to_json(),
    )];
    for (i, q) in overview.queues.iter().enumerate() {
        let text = format!(
            "{} · {} incoming · {} outgoing",
            destination(&q.instance),
            q.incoming,
            q.outgoing
        );
        rows.push(row(
            &format!("insight:sync:queue:{i}"),
            queries::QUEUE,
            Line {
                text: text.into(),
                detail: "".into(),
            }
            .to_json(),
        ));
    }
    for p in &overview.pending {
        let text = format!(
            "{} · {} · {}{}{}",
            direction(p.direction),
            destination(&p.instance),
            outcome(p.outcome),
            also(p.subject.as_ref()),
            also(p.message.as_ref())
        );
        rows.push(row(
            &format!("insight:sync:pending:{}", p.id),
            queries::PENDING,
            Line {
                text: text.into(),
                detail: "".into(),
            }
            .to_json(),
        ));
    }
    for c in &overview.history {
        let at = chrono::DateTime::from_timestamp(c.at, 0)
            .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_default();
        let text = format!(
            "{} · {} · {} · {} items · {at}{}",
            direction(c.activity.direction),
            destination(&c.activity.instance),
            outcome(c.summary.outcome),
            c.summary.count,
            also(c.summary.message.as_ref())
        );
        rows.push(row(
            &format!("insight:sync:history:{}", c.seq),
            queries::HISTORY,
            Line {
                text: text.into(),
                detail: c.summary.subjects.join(", ").into(),
            }
            .to_json(),
        ));
    }
    Ok(rows)
}

pub fn run(
    spec: &str,
    record: Option<&str>,
    _uid: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    Some(match InsightRun::parse(spec)? {
        InsightRun::OpenSource { address } => Ok(Box::new(OpenSource { address }) as Box<dyn Run>),
        InsightRun::RecordState => match record {
            Some(uid) => Ok(Box::new(InspectRecord {
                record: uid.to_string(),
            }) as Box<dyn Run>),
            None => Err("A Record's source state is asked for a Record.".into()),
        },
        InsightRun::Preview { resource } => {
            Ok(Box::new(PreviewResource { resource }) as Box<dyn Run>)
        }
        InsightRun::Source(command) => Ok(Box::new(SourceRun { command }) as Box<dyn Run>),
        keep @ (InsightRun::KeepOffline { .. }
        | InsightRun::KeepInterval { .. }
        | InsightRun::RegisterCopy { .. }) => match record {
            Some(uid) => Ok(Box::new(KeepResource {
                record: uid.to_string(),
                keep,
            }) as Box<dyn Run>),
            None => Err("A media reference is kept for a Record.".into()),
        },
    })
}

struct KeepResource {
    record: String,
    keep: InsightRun,
}

impl Run for KeepResource {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, _ctx: RunCtx) -> Work {
        Box::pin(async move {
            use engine::sources::Command;
            let KeepResource { record, keep } = *self;
            let place = |r: Option<u32>| r.map(|i| i as usize);
            let request = match keep {
                InsightRun::KeepOffline { representation } => Command::Download {
                    record,
                    representation: place(representation),
                },
                InsightRun::KeepInterval {
                    start_ms,
                    end_ms,
                    representation,
                } => Command::RetainInterval {
                    record,
                    start_ms,
                    end_ms,
                    representation: place(representation),
                },
                InsightRun::RegisterCopy { path } => Command::Register {
                    record,
                    path: path.to_string(),
                },
                _ => {
                    return Err(Arc::<str>::from(
                        "This is not a request to keep a media reference.",
                    ));
                }
            };
            engine
                .act(engine::actions::Action::Sources { request }, None)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            Ok(None::<Reply>)
        })
    }
}

struct SourceRun {
    command: SourceCommand,
}

impl Run for SourceRun {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, _ctx: RunCtx) -> Work {
        Box::pin(async move {
            use engine::sources::Command;
            let SourceRun { command } = *self;
            let request = match command {
                SourceCommand::Preview {
                    uri,
                    selected,
                    bindings,
                    refresh,
                } => Command::Preview {
                    uri: uri.to_string(),
                    selected,
                    bindings,
                    refresh,
                },
                SourceCommand::Import {
                    uri,
                    selected,
                    bindings,
                    revision,
                    update,
                } => Command::Import {
                    uri: uri.to_string(),
                    selected,
                    bindings,
                    revision: revision.to_string(),
                    update,
                },
                SourceCommand::Export {
                    uri,
                    selected,
                    destination,
                    media,
                } => Command::Export {
                    uri: uri.to_string(),
                    selected,
                    destination: destination.to_string(),
                    media,
                },
                SourceCommand::Audit { uri } => Command::Audit {
                    uri: uri.to_string(),
                    inverses: Vec::new(),
                },
                SourceCommand::Extract { uri, destination } => Command::Extract {
                    uri: uri.to_string(),
                    destination: destination.to_string(),
                },
                SourceCommand::Activate { record } => Command::Activate {
                    record: record.to_string(),
                },
            };
            let outcome = engine
                .act(engine::actions::Action::Sources { request }, None)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            Ok(Some(Reply::new(SourceAnswer(
                outcome.data.unwrap_or(J::Null),
            ))))
        })
    }
}

struct PreviewResource {
    resource: Arc<str>,
}

impl Run for PreviewResource {
    fn preview(&self) -> bool {
        true
    }

    fn start(self: Box<Self>, _engine: Arc<engine::Engine>, _ctx: RunCtx) -> Work {
        Box::pin(async move {
            let resource: lince_resources::Resource = serde_json::from_str(&self.resource)
                .map_err(|e| Arc::<str>::from(format!("the reference could not be read: {e}")))?;
            let picture = tokio::task::spawn_blocking(move || preview_picture(&resource))
                .await
                .map_err(|_| Arc::<str>::from("The source could not be previewed"))?
                .map_err(Arc::<str>::from)?;
            Ok(Some(Reply::new(lince_insight::runs::ResourcePreview(
                picture.into(),
            ))))
        })
    }
}

const PREVIEW_IMAGE_BYTES: u64 = 64 << 20;
const PREVIEW_VIDEO: (u32, u32) = (512, 288);
const PREVIEW_WIDTH: u32 = 512;

fn preview_picture(resource: &lince_resources::Resource) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let library = engine::sources::library().map_err(|e| e.to_string())?;
    let tile = if resource.media_type.starts_with("image/") {
        let mut reader = lince_resources::RangeReader::open(library, resource)?;
        if reader.len() > PREVIEW_IMAGE_BYTES {
            return Err("Images are limited to 64 MiB".into());
        }
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if resource
            .hash
            .as_ref()
            .is_some_and(|hash| !hash.eq_ignore_ascii_case(&lince_resources::fingerprint(&bytes)))
        {
            return Err("The image does not match its content hash".into());
        }
        let Some(region) = resource.locator.region else {
            return Ok(bytes);
        };
        let decoded = image::load_from_memory(&bytes)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        lince_document::Tile {
            width: decoded.width(),
            height: decoded.height(),
            rgba: decoded.into_raw(),
        }
        .crop(region)?
    } else if resource.media_type.starts_with("video/") {
        let rgba =
            lince_resources::video::preview(&library, resource, PREVIEW_VIDEO.0, PREVIEW_VIDEO.1)?;
        lince_document::Tile {
            width: PREVIEW_VIDEO.0,
            height: PREVIEW_VIDEO.1,
            rgba,
        }
    } else {
        let mut reader = lince_document::Reader::open_resource(library, resource)?;
        reader.excerpt(&resource.locator, PREVIEW_WIDTH)?
    };
    encode_tile(tile)
}

fn encode_tile(tile: lince_document::Tile) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut out = Vec::with_capacity(tile.rgba.len() / 4);
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
        .write_image(
            &tile.rgba,
            tile.width,
            tile.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(out)
}

struct InspectRecord {
    record: String,
}

impl Run for InspectRecord {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, _ctx: RunCtx) -> Work {
        Box::pin(async move {
            let data = inspect(&engine, &self.record)
                .await
                .map_err(Arc::<str>::from)?;
            Ok(Some(Reply::new(RecordState(card_state(&data)))))
        })
    }
}

async fn inspect(engine: &engine::Engine, record: &str) -> Result<J, String> {
    let request = engine::sources::Command::Inspect {
        record: record.to_string(),
    };
    let outcome = engine
        .act(engine::actions::Action::Sources { request }, None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(outcome.data.unwrap_or(J::Null))
}

fn declared_change(action: &J) -> Option<engine::actions::Action> {
    use engine::actions::Action;
    serde_json::from_value::<Action>(action.clone())
        .ok()
        .filter(|a| {
            matches!(
                a,
                Action::AssertRecord { .. }
                    | Action::RetractRecord { .. }
                    | Action::SetQuantityExact { .. }
            )
        })
}

fn card_state(data: &J) -> J {
    let list = |v: &J| v.as_array().cloned().unwrap_or_default();
    let controls = &data["controls"];
    let quantities: Vec<J> = list(&controls["quantities"])
        .iter()
        .enumerate()
        .filter(|(_, c)| c["label"].is_string() && c["value"].is_string())
        .map(|(i, c)| json!({ "label": c["label"], "index": i }))
        .collect();
    let actions: Vec<J> = list(&controls["actions"])
        .iter()
        .enumerate()
        .filter(|(_, c)| declared_change(&c["action"]).is_some())
        .map(|(i, c)| json!({ "label": c["label"].as_str().unwrap_or(""), "index": i }))
        .collect();
    let related: Vec<J> = list(&data["related"])
        .iter()
        .map(|r| match r["uri"].as_str() {
            Some(uri) => json!({ "uri": uri, "predicate": r["predicate"], "direction": r["direction"] }),
            None => json!({ "uid": r["uid"], "title": r["title"], "quantity": r["quantity"], "predicate": r["predicate"], "direction": r["direction"] }),
        })
        .collect();
    json!({ "record": data["record"], "resource": data["resource"], "local": data["local"].is_object(), "cached": data["cached"], "related": related, "quantities": quantities, "actions": actions })
}

pub(crate) async fn record_change(
    engine:&engine::Engine,record:&str,control:Control,
) -> Result<engine::actions::Action,String> {
    let data = inspect(engine, record).await?;
    let uid = data["record"].as_str().unwrap_or(record);
    let action = match control {
        Control::Quantity(i) => {
            let amount = data["controls"]["quantities"][i as usize]["value"]
                .as_str()
                .ok_or("This Record no longer declares that quantity.")?;
            engine::actions::Action::SetQuantityExact {
                target: uid.to_string(),
                amount: amount.to_string(),
            }
        }
        Control::Action(i) => declared_change(&data["controls"]["actions"][i as usize]["action"])
            .ok_or("This Record no longer declares that change.")?,
    };
    Ok(action)
}

struct OpenSource {
    address: Arc<str>,
}

impl Run for OpenSource {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, _ctx: RunCtx) -> Work {
        Box::pin(async move {
            let failed = |e: &dyn std::fmt::Display| Arc::<str>::from(e.to_string());
            let reference = serde_json::from_value(json!({ "target": &*self.address }))
                .map_err(|e| failed(&e))?;
            let request = engine::sources::Command::Open {
                reference,
                record: None,
            };
            let outcome = engine
                .act(engine::actions::Action::Sources { request }, None)
                .await
                .map_err(|e| failed(&e))?;
            Ok(Some(Reply::new(SourceAnswer(
                outcome.data.unwrap_or(J::Null),
            ))))
        })
    }
}

async fn greeting(cell: cell::CellRuntime) -> super::runs::Outcome {
    use cell::fiote::laboratory::{HELLO, Options, Preparation};
    let host = cell
        .fiote
        .as_ref()
        .ok_or_else(|| Arc::<str>::from("Fiote is unavailable in this Cell"))?;
    let prepared = match host
        .laboratory_prepare(&Options::default())
        .await
        .map_err(Arc::<str>::from)?
    {
        Preparation::Setup { detail, .. } => return Err(Arc::<str>::from(detail)),
        Preparation::Ready(prepared) => prepared,
    };
    let thread = prepared
        .report
        .thread
        .clone()
        .ok_or_else(|| Arc::<str>::from("The test conversation was not made."))?;
    let send = engine::actions::Action::CreateMessage {
        thread,
        body: HELLO.to_string(),
        content: Vec::new(),
        author: None,
        state: nucleus::MessageState::Finished,
        parent: None,
        references: Vec::new(),
    };
    cell.engine
        .act(send, None)
        .await
        .map_err(|e| Arc::<str>::from(e.to_string()))?;
    let (_waiting, cancel) = tokio::sync::watch::channel(false);
    let report = host.laboratory_verify(prepared.report, cancel).await;
    let report = serde_json::to_value(&report).map_err(|e| Arc::<str>::from(e.to_string()))?;
    Ok(Some(Reply::new(crate::driver::panel::Greeting(report))))
}

fn attached_preview(
    resource: lince_resources::Resource,
    bytes: Vec<u8>,
) -> Result<Vec<u8>, String> {
    if !resource
        .hash
        .as_ref()
        .is_some_and(|h| h.eq_ignore_ascii_case(&lince_resources::fingerprint(&bytes)))
    {
        return Err("The Organ returned a different attachment".into());
    }
    if resource.media_type.starts_with("image/") {
        let Some(region) = resource.locator.region else {
            return Ok(bytes);
        };
        let image = image::load_from_memory(&bytes)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        return encode_tile(
            lince_document::Tile {
                width: image.width(),
                height: image.height(),
                rgba: image.into_raw(),
            }
            .crop(region)?,
        );
    }
    let mut reader = lince_document::Reader::from_bytes(bytes, &resource.title)?;
    encode_tile(reader.excerpt(&resource.locator, PREVIEW_WIDTH)?)
}

async fn remote_preview(
    sessions: &super::sync::Sessions,
    organ: &str,
    uid: &str,
    row: &J,
) -> Result<RemotePreview, String> {
    use base64::Engine as _;
    let resource: lince_resources::Resource = serde_json::from_value(row["extension"].clone())
        .map_err(|_| "Invalid remote media reference")?;
    let label: Arc<str> = format!("{organ} · {} · {}", resource.title, resource.media_type).into();
    if !resource.media_type.starts_with("image/")
        && !matches!(
            resource.media_type.as_str(),
            "application/pdf" | "application/epub+zip"
        )
    {
        return Ok(RemotePreview {
            label,
            picture: None,
        });
    }
    let request = engine::sources::Command::ReadAttachment {
        record: uid.into(),
        hash: resource
            .hash
            .clone()
            .ok_or("The Organ has no verified copy of this source")?,
    };
    let data = sessions
        .act(organ, engine::actions::Action::Sources { request })
        .await?;
    let content = data["content"]
        .as_str()
        .filter(|s| s.len() <= 5_592_408)
        .ok_or("Invalid remote attachment")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content)
        .map_err(|e| e.to_string())?;
    let picture = tokio::task::spawn_blocking(move || attached_preview(resource, bytes))
        .await
        .map_err(|e| e.to_string())??;
    Ok(RemotePreview {
        label,
        picture: Some(picture.into()),
    })
}

impl super::Adapter {
    pub(super) fn remote_source_run(
        &mut self,
        id: MutationId,
        record: Option<u64>,
        spec: &str,
    ) -> bool {
        let Some(record) = record else { return false };
        let Some((organ, _)) = self.organ_of(record) else {
            return false;
        };
        if !matches!(InsightRun::parse(spec), Some(InsightRun::RecordState)) {
            return false;
        }
        let Some(uid) = super::lock(&self.interner).uid(record).cloned() else {
            return false;
        };
        let sessions = self.sharing.clone();
        self.runs.start(id, false, move |ctx| Box::pin(async move {
            let query = json!({"source":"record","where":[{"uid_eq":&*uid}],"fields":["uid","extension"],
                "include":{"extension":{"namespace":lince_resources::RESOURCE_NAMESPACE}},"limit":1});
            let mut feed = sessions.subscribe(&organ, serde_json::from_value(query).map_err(|e| e.to_string())?).await?;
            loop {
                let rows = feed.next().await?;
                let row = rows.first().filter(|r| r["uid"].as_str() == Some(&*uid)).ok_or("Record access ended")?;
                if row["extension"].is_null() {
                    return Ok(None);
                }
                let preview = remote_preview(&sessions, &organ, &uid, row).await?;
                ctx.progress(crate::bus::Progress {
                    partial: Some(Reply::new(preview)),
                    ..Default::default()
                });
            }
        }));
        true
    }

    pub(super) fn laboratory_run(&mut self, id: MutationId, spec: &str) -> bool {
        if spec != crate::driver::panel::GREETING {
            return false;
        }
        let cell = self.runtime.clone();
        self.runs
            .start(id, false, move |_ctx| Box::pin(greeting(cell)));
        true
    }

    pub(super) fn insight_subscribe(
        &mut self,
        sub: SubId,
        query: InsightQuery,
        demand: &crate::bus::SubDemand,
    ) {
        match query {
            InsightQuery::Information => {
                let state = self.runtime.information.as_ref().map(|c| c.state.clone());
                let (alive, mut gone) = tokio::sync::oneshot::channel::<()>();
                if let Some(mut follow) = state.clone() {
                    let changed = self.notices_changed.clone();
                    tokio::spawn(async move {
                        loop {
                            tokio::select! {
                                _ = &mut gone => return,
                                r = follow.changed() => {
                                    if r.is_err() || changed.send(()).is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                    });
                }
                self.computed_subscribe(
                    sub,
                    Arc::new(Information {
                        state,
                        _alive: alive,
                    }),
                    demand,
                );
            }
            InsightQuery::Sync { pages } => {
                self.computed_subscribe(sub, Arc::new(Sync { pages }), demand)
            }
        }
    }

    pub(super) async fn insight_action(&mut self, id: MutationId, action: InsightAction) {
        let result=if let Some(command)=update_command(&action) {
            self.insight_update(command)
        } else {
            match prepare(&self.runtime.engine,&action).await {
                Ok(change)=>perform(&self.runtime.engine,change).await,
                Err(reason)=>Err(reason),
            }
        };
        self.receipt(
            id,
            result
                .map(|()| MutationOk {
                    record_rev: 0,
                    warnings: Vec::new(),
                    created: None,
                })
                .map_err(Arc::from),
        );
    }

    fn insight_update(&self, command: cell::information::UpdateCommand) -> Result<(), String> {
        match &self.runtime.information {
            Some(channel) => channel.request(command),
            None => Err("The update service is not connected.".into()),
        }
    }
}

pub(crate) fn update_command(action:&InsightAction)->Option<cell::information::UpdateCommand> {
    use cell::information::UpdateCommand;
    Some(match action {
        InsightAction::CheckUpdates=>UpdateCommand::Check,
        InsightAction::AutomaticUpdates{on}=>UpdateCommand::Automatic(*on),
        InsightAction::DownloadUpdate=>UpdateCommand::DownloadAndRestart,
        _=>return None,
    })
}

#[derive(serde::Serialize)]
pub(crate) enum Change {
    Policy{before:nucleus::sync::Retention,after:nucleus::sync::Retention},
    Clear{through:Option<i64>},
    Record(Box<engine::actions::Action>),
}

pub(crate) async fn prepare(engine:&engine::Engine,action:&InsightAction)->Result<Change,String> {
    let pool=&engine.store.pool;
    Ok(match action {
        InsightAction::SyncKeep{..}|InsightAction::SyncHistory{..}=>{
            let before=store::sync_activity::retention(pool).await.map_err(|e|e.to_string())?;
            let mut after=before;
            if let InsightAction::SyncKeep{days}=action {after.seconds=u64::from(*days)*86_400;}
            if let InsightAction::SyncHistory{on}=action {after.enabled=*on;}
            if !after.valid() {return Err("Invalid sync history limits".into());}
            Change::Policy{before,after}
        }
        InsightAction::SyncClear=>Change::Clear{through:store::sync_activity::latest(pool)
            .await.map_err(|e|e.to_string())?},
        InsightAction::RecordControl{record,control}=>Change::Record(Box::new(
            record_change(engine,record,*control).await?)),
        _=>return Err("Use an Information page update decision".into()),
    })
}

pub(crate) async fn perform(engine:&engine::Engine,change:Change)->Result<(),String> {
    match change {
        Change::Policy{after,..}=>engine.set_sync_history_policy(after).await.map_err(|e|e.to_string()),
        Change::Clear{through}=>store::sync_activity::clear_reviewed(&engine.store.pool,through)
            .await.map_err(|e|e.to_string()),
        Change::Record(action)=>engine.act(*action,None).await.map(|_|()).map_err(|e|e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cards_state_offers_only_what_a_card_may_do() {
        let data = json!({
            "record": "rec_1",
            "resource": null,
            "related": [
                { "uri": "file:///a.lingua", "title": "file:///a.lingua", "predicate": "cites", "direction": "out" },
                { "uid": "rec_2", "title": "Glass", "quantity": "3", "predicate": "part of", "direction": "in", "resource": { "uri": "x" } },
            ],
            "controls": {
                "quantities": [{ "label": "Done", "value": "0" }, { "label": "No value" }, { "label": "Half", "value": "0.5" }],
                "actions": [{ "label": "Not an action", "action": { "nothing": true } }, { "action": 7 }],
            },
        });
        let state = card_state(&data);
        assert_eq!(
            state["quantities"],
            json!([{ "label": "Done", "index": 0 }, { "label": "Half", "index": 2 }]),
            "SV71: the place in the Record's own list"
        );
        assert_eq!(
            state["actions"],
            json!([]),
            "what is not an assertion, a retraction or an exact quantity is not offered"
        );
        assert_eq!(
            state["related"][1],
            json!({ "uid": "rec_2", "title": "Glass", "quantity": "3", "predicate": "part of", "direction": "in" })
        );
        assert!(
            state.get("controls").is_none(),
            "the engine's action JSON stays in the adapter"
        );
        assert_eq!(card_state(&J::Null)["quantities"], json!([]));
    }

    #[test]
    fn the_information_row_says_what_the_service_holds() {
        let i = cell::information::Information {
            version: "0.7.0".into(),
            revision: "unknown".into(),
            directory: "/data/lince".into(),
            executable: "/bin/lince".into(),
            address: Some("127.0.0.1:6174".into()),
            last_updated: None,
            last_checked: None,
            automatic: false,
            server: false,
            checks_enabled: true,
            phase: cell::information::UpdatePhase::ReadyToRestart,
            update: None,
            note: "This build can replace itself.".into(),
            error: None,
        };
        let info = info(&i);
        assert!(info.connected && info.phase == Phase::Installed && info.availability.is_none());
        assert_eq!(
            &*info.note, "This build can replace itself.",
            "IF10: before any check, the build's own note"
        );
        let r = row("insight:information", queries::INFORMATION, info.to_json());
        let data: J =
            serde_json::from_str(r["insight_data"].as_str().unwrap_or_default()).unwrap_or(J::Null);
        assert_eq!(Info::from_json(&data), info);
    }
}
