//! Insight's typed queries and actions (`lince_insight::{queries, actions}`), answered by
//! the adapter.
//!
//! Both queries are computed results (`super::computed`, P-73): an unchanged result sends nothing.
//! Information is the Cell's information service as one row; it follows the service's own state,
//! not the Cell's data, so a task per subscription waits on that state and wakes the adapter's
//! loop through the channel the notice log uses (`Event::Notices`: the Program's own state
//! changed), and ends with the subscription. Sync activity is the engine's sync overview, read
//! again at each sync event, its history read page by page up to the pages asked for. The update
//! commands go to the update service's queue; the history policy and clearing go to the engine
//! and the store, as the local session's sync administration does.

use std::sync::Arc;

use lince_insight::actions::{Control, InsightAction};
use lince_insight::queries::{self, Availability, Info, InsightQuery, Line, Phase, SyncSummary};
use nucleus::sync::{Destination, Direction, Instance, Outcome};
use serde_json::{Value as J, json};

use super::runs::{Run, RunCtx, Work};
use crate::bus::{MutationId, MutationOk, Reply, SubId};
use lince_insight::runs::{InsightRun, RecordState, SourceAnswer, SourceCommand};

/// The Cell's information service as one row.
pub struct Information {
    state: Option<tokio::sync::watch::Receiver<cell::information::Information>>,
    /// Dropped with the subscription: the task that follows the service ends.
    _alive: tokio::sync::oneshot::Sender<()>,
}

impl super::computed::Query for Information {
    /// The service's state changed (its follower wakes the loop as the notice log does).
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

/// This Cell's sync activity.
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

/// The information service's state in the components' words.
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

/// The sync section's rows (IF28–IF35): the summary, the queues, the pending items, then the
/// history newest first, `pages` pages of it at most. A history entry carries when it happened
/// (UTC), which stays true while the row is shown.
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

/// Insight's run parser, for `runs::RUNNERS`: `None` for another component's spec.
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

/// The card's extras of a Record's media reference (SV67, SV69): keeping the file or one of its
/// alternatives offline, keeping an interval of a video, or registering a local copy — the
/// engine's own source commands for that Record. Answered with nothing: the card asks again.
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

/// One of the Sources section's commands (SV37–SV55): the engine's own source command through the
/// local Cell, built here from the typed request — a preview, an import, an export, a folder's
/// link audit, an extraction, or the reviewed source's rules — and its answer handed back as it
/// is. The engine checks who may do each (an import needs `record:create`, the rules
/// `frequency:create`; exports, audits and extractions the local owner session).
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

/// A source's preview: the picture of a media reference, made on a blocking thread of the Cell's
/// runtime, a few at a time (`runs::PREVIEWS`).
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

/// The largest image file a preview reads.
const PREVIEW_IMAGE_BYTES: u64 = 64 << 20;
/// A video's preview frame and a document's excerpt, px.
const PREVIEW_VIDEO: (u32, u32) = (512, 288);
const PREVIEW_WIDTH: u32 = 512;

/// The picture of `resource` as encoded bytes: an image's own file (checked against its content
/// hash; cut to its region as a PNG when the reference names one), a video's frame or a
/// document's excerpt as a PNG.
fn preview_picture(resource: &lince_resources::Resource) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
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

/// A Record's source state (SV65): the engine's own inspection through the local Cell, cut to
/// what a card may show and offer (`runs::RecordState`).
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

/// The engine's inspection of Record `record` as a source: its resource, what is related to it and
/// the controls it declares, as far as the local session may read them.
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

/// A declared change a card may apply (SV71): an assertion, a retraction or an exact quantity,
/// nothing else of the engine's actions.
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

/// The inspection cut to a card's state: each offered control with its place in the Record's own
/// list, which `InsightAction::RecordControl` names; the engine's action JSON never leaves here.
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

/// Shared by the card and the behavior review. Only the current declaration
/// at this index can supply an action. A caller never supplies action JSON.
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

/// Opening a source (SV7–SV19): the engine's own source command through the local Cell, its
/// answer handed to the view as it is.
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

/// One greeting through the user's own assistant (the Laboratory panel's "Test real Fiote
/// conversation", `driver::panel::GREETING`): the backend prepares a test thread on the first
/// Fiote with its chosen connection (model tools off for that thread), the greeting goes in as
/// any message of the user's does, and the backend waits for the finished reply and reads it
/// back from storage (two minutes at most). A connection that is not set up is refused with the
/// backend's own line; setting it up is the Fiotes element's. The run's Stop ends the wait; the
/// conversation is retained either way.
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

impl super::Adapter {
    /// The Laboratory's greeting through the user's own assistant ([`greeting`]): it needs the
    /// Cell's assistant, which a run of the components' table does not get. `false`: another run.
    pub(super) fn laboratory_run(&mut self, id: MutationId, spec: &str) -> bool {
        if spec != crate::driver::panel::GREETING {
            return false;
        }
        let cell = self.runtime.clone();
        self.runs
            .start(id, false, move |_ctx| Box::pin(greeting(cell)));
        true
    }

    /// Opens Insight query `query` as computed subscription `sub`.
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

    /// Does Insight action `action` and answers its receipt; a refusal carries the reason the
    /// page shows (IF11, IF17, IF38).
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

/// The same three native requests are used by the page and by one-use
/// operator decisions. The page owns the restart itself.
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
