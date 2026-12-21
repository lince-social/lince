//! What a lesson's sample Cell holds before its first step, beyond the two sample Records: the
//! prepared second party of the old `instinct/practice/community.rs` and
//! `instinct/practice/commitments.rs`.
//!
//! [`prepare`] is called once, when a sample Cell is created (`Server::open` of `practice.rs`),
//! with the lesson's subject. By subject it prepares, with the engine's own calls:
//! - the sample's Organ identity ("Practice personal Organ"), for every subject below;
//! - a second Cell, the **peer** ("Practice shared Organ"), in `peer/` inside the sample's
//!   directory, with its own engine, identity and loopback endpoint, for the lessons about other
//!   Organs: reachable by its pairing code, already a contact where the lesson starts after
//!   pairing, with a shared Record, saved outgoing mail and a published announcement where the
//!   lesson needs them;
//! - a giver, a receiver, their signing keys and a transfer between them, agreed by the receiver;
//! - the sample user of the access lesson, the conflicting Record of the import lesson, the note
//!   and selection of the folder-sync lesson, the files of the file-copy lesson.
//!
//! Nothing is handed back to hold: the peer and the local services stop by themselves when the
//! sample Cell's database is closed, and `peer/` is removed with the sample's directory. A kept
//! sample that is opened again has no running peer.
//!
//! The values a lesson asks the user to type (the peer's Organ UID, its pairing code, the shared
//! Record, the discovery service) are written into one Record of the sample Cell, "Practice shared
//! Organ: what to enter".
use engine::actions::Action;
use serde_json::{Value, json};
use std::{future::Future, path::Path, pin::Pin, sync::Arc, time::Duration};

/// The peer Cell's directory, inside the sample's.
const PEER: &str = "peer";

/// Subjects whose sample gets the prepared identity (the old `community::subjects`).
fn prepares(subject: &str) -> bool {
    matches!(
        subject,
        "learn-organ"
            | "contacts"
            | "access-control"
            | "organ-sync"
            | "devices"
            | "mail"
            | "discovery"
            | "conversations"
            | "calls"
            | "learn-transfer"
            | "transfer-automation"
            | "instinct-import"
            | "learn-sync"
            | "blob-sync"
            | "backup"
    )
}

/// Subjects whose sample gets the peer Cell, both served on loopback. Another Organ is reached
/// only through its endpoint, so the peer is opened where it can be reached and nowhere else.
fn has_peer(subject: &str) -> bool {
    matches!(
        subject,
        "learn-organ"
            | "contacts"
            | "organ-sync"
            | "devices"
            | "mail"
            | "discovery"
            | "conversations"
            | "calls"
            | "blob-sync"
    )
}

/// Subjects that start with the peer already a contact, in both directions ("contacts" leaves the
/// pairing to the user; "devices" needs none).
fn paired(subject: &str) -> bool {
    shares(subject) || subject == "learn-organ"
}

/// Subjects that start with a Record selected for sharing with the peer.
fn shares(subject: &str) -> bool {
    matches!(
        subject,
        "organ-sync" | "mail" | "discovery" | "conversations" | "calls" | "blob-sync"
    )
}

fn text<E: std::fmt::Display>(error: E) -> String {
    error.to_string()
}

async fn act(
    runtime: &cell::CellRuntime,
    action: Action,
) -> Result<engine::actions::ActionOutcome, String> {
    runtime.engine.act(action, None).await.map_err(text)
}

/// The uid an action created, or `missing`.
async fn create(
    runtime: &cell::CellRuntime,
    action: Action,
    missing: &'static str,
) -> Result<String, String> {
    act(runtime, action)
        .await?
        .created
        .ok_or_else(|| missing.to_owned())
}

/// A task that is stopped when its owner is dropped.
struct Worker(tokio::task::JoinHandle<()>);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What runs beside the sample Cell: the local services of both Cells and the peer Cell. Dropping
/// it stops the services and closes the peer.
#[derive(Default)]
struct Second {
    workers: Vec<Worker>,
    peer: Option<cell::CellRuntime>,
}

impl Drop for Second {
    fn drop(&mut self) {
        self.workers.clear();
        if let Some(peer) = self.peer.take()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            handle.spawn(close(peer));
        }
    }
}

async fn close(runtime: cell::CellRuntime) {
    runtime.commands.shutdown().await;
    if let Some(wire) = runtime.wire.write().await.take() {
        wire.endpoint().close().await;
    }
    runtime.store.pool.close().await;
}

/// Prepares the sample Cell `sample`, just created in `directory`, for the lesson `subject`.
/// Answers the uids of the prepared Records, to be listed with the sample's own
/// (`Manifest::records`). A subject with nothing to prepare answers at once with none.
///
/// At most 30 s. On failure everything started here is stopped; the caller discards the sample.
pub async fn prepare(
    sample: &cell::CellRuntime,
    directory: &Path,
    subject: &str,
) -> Result<Vec<String>, String> {
    if subject == "learn-fiote" {
        return fiote_proposal(sample).await;
    }
    if !prepares(subject) {
        return Ok(Vec::new());
    }
    tokio::time::timeout(Duration::from_secs(30), build(sample, directory, subject))
        .await
        .unwrap_or_else(|_| Err("Preparing the lesson's second party timed out.".into()))
}

/// The fresh practice Cell has one seeded conversation. Give it a suggestion
/// directly, without sending anything to an agent or granting it access.
async fn fiote_proposal(sample: &cell::CellRuntime) -> Result<Vec<String>, String> {
    use cell::{FioteRequest, FioteService};
    let host = sample
        .fiote
        .as_ref()
        .ok_or("The practice Fiote is missing.")?;
    host.handle(FioteRequest::Directory).await?;
    let list = host
        .handle(FioteRequest::ThreadList {
            query: Default::default(),
        })
        .await?
        .thread_list
        .ok_or("The practice threads are missing.")?;
    let [row] = list.rows.as_slice() else {
        return Err("Expected one initial Fiote conversation.".into());
    };
    let author = row
        .source
        .clone()
        .ok_or("The practice thread has no Fiote.")?;
    let message = create(sample, Action::CreateMessage {
        thread: row.thread.clone(),
        body: "Would you like me to draft a checklist for adding a contact? Nothing has changed yet.".into(),
        content: vec![],
        author: Some(author),
        state: nucleus::MessageState::Finished,
        parent: None,
        references: vec![],
    }, "Could not prepare the Fiote suggestion.").await?;
    Ok(vec![row.thread.clone(), message])
}

async fn build(
    sample: &cell::CellRuntime,
    directory: &Path,
    subject: &str,
) -> Result<Vec<String>, String> {
    let mut records = Vec::new();
    let mut second = Second::default();
    let primary = identity(sample, directory, "Practice personal Organ").await?;
    if has_peer(subject) {
        second_party(
            sample,
            directory,
            subject,
            &primary,
            &mut second,
            &mut records,
        )
        .await?;
    }
    if subject == "access-control" {
        records.push(access(sample).await?);
    }
    if matches!(subject, "learn-transfer" | "transfer-automation") {
        records.extend(transfer(sample, directory, subject == "transfer-automation").await?);
    }
    if subject == "instinct-import" {
        act(
            sample,
            Action::CreateRecord {
                slug: Some("protein".into()),
                kind: nucleus::RecordKind::Plain,
                head: "A deliberately conflicting practice Record".into(),
                body: "Cancel this preview; importing must not replace this Record.".into(),
                quantity: 0.0,
            },
        )
        .await?;
    }
    if subject == "learn-sync" {
        records.extend(disk(sample, directory).await?);
    }
    if second.peer.is_some() || !second.workers.is_empty() {
        let closed = sample.store.pool.close_event();
        tokio::spawn(async move {
            closed.await;
            drop(second);
        });
    }
    records.retain(|uid| nucleus::valid_uid(uid, "r"));
    Ok(records)
}

/// The Cell's Organ gets its keys, a current roster and a name. Answers the Organ's uid.
async fn identity(runtime: &cell::CellRuntime, path: &Path, name: &str) -> Result<String, String> {
    let engine = &runtime.engine;
    let organ = store::organs::local(&engine.store.pool)
        .await
        .map_err(text)?
        .ok_or("The sample Organ is missing.")?;
    engine.set_root_key_path(path.join("root.key"));
    engine.set_sealing_keyring_path(path.join("sealing.json"));
    let signer = engine.operational_key_for(&organ.uid).await.map_err(text)?;
    engine.set_signer(signer.clone()).await.map_err(text)?;
    engine.set_organ_signer(signer).await.map_err(text)?;
    engine.renew_local_roster().await.map_err(text)?;
    act(
        runtime,
        Action::EditRecordText {
            target: organ.uid.clone(),
            head: Some(name.into()),
            body: None,
        },
    )
    .await?;
    Ok(organ.uid)
}

/// A new Cell in `path`, as a sample Cell is opened but without an assistant.
async fn open(path: &Path) -> Result<cell::CellRuntime, String> {
    let engine = engine::Engine::open(&format!("sqlite://{}", path.join("cell.db").display()))
        .await
        .map_err(text)?;
    engine.set_command_directory(path).map_err(text)?;
    engine
        .install_karma_runtime_config(
            engine::karma_runtime::KarmaDeadlineDirectorConfig::for_host(
                "instinct-practice".into(),
            )
            .map_err(text)?,
        )
        .map_err(text)?;
    let engine = Arc::new(engine);
    Ok(cell::CellRuntime {
        commands: cell::terminal::commands::CommandHost::new(path.join("commands")),
        store: engine.store.clone(),
        engine,
        lanes: Arc::new(cell::LaneHub::new()),
        wire: Default::default(),
        fiote: None,
        speech: None,
        information: None,
    })
}

/// The Cell answers on a loopback endpoint of its own, accepts Organs it does not know yet and
/// announces itself to nobody.
async fn serve(runtime: &cell::CellRuntime, path: &Path) -> Result<Worker, String> {
    let worker = Worker(
        runtime
            .start_loopback_peer(&path.join("network.key"))
            .await
            .map_err(text)?,
    );
    runtime.engine.create_organ_identity().await.map_err(text)?;
    store::cells::set_config(
        &runtime.store.pool,
        "lince.discovery",
        &json!({"accept_unknown":true,"local":false,"reach":"local"}),
    )
    .await
    .map_err(text)?;
    Ok(worker)
}

async fn wire_of(
    runtime: &cell::CellRuntime,
    missing: &'static str,
) -> Result<Arc<engine::wire::Wire>, String> {
    runtime
        .wire
        .read()
        .await
        .clone()
        .ok_or_else(|| missing.to_owned())
}

/// The peer Cell and what the lesson needs of it. The peer and the services are given to `second`
/// as soon as they exist, so that a failure further down stops them.
async fn second_party(
    sample: &cell::CellRuntime,
    directory: &Path,
    subject: &str,
    primary: &str,
    second: &mut Second,
    records: &mut Vec<String>,
) -> Result<(), String> {
    let peer_path = directory.join(PEER);
    std::fs::create_dir(&peer_path).map_err(text)?;
    let peer = open(&peer_path).await?;
    second.peer = Some(peer.clone());
    let peer_uid = identity(&peer, &peer_path, "Practice shared Organ").await?;
    second.workers.push(serve(sample, directory).await?);
    second.workers.push(serve(&peer, &peer_path).await?);
    let wire = wire_of(&peer, "The prepared peer is unavailable.").await?;
    let primary_wire = wire_of(sample, "The practice connection is unavailable.").await?;
    let invite = wire.pairing_invite().await.map_err(text)?;
    let mut values = vec![
        format!("Organ UID: {peer_uid}"),
        format!("Pairing code: {}", invite.encode()),
    ];
    if paired(subject) {
        primary_wire
            .pair_with(&invite, "Practice shared Organ")
            .await
            .map_err(text)?;
        wire.pair_with(
            &primary_wire.pairing_invite().await.map_err(text)?,
            "Practice personal Organ",
        )
        .await
        .map_err(text)?;
        primary_wire
            .reconnect_contact(&peer_uid)
            .await
            .map_err(text)?;
    }
    if shares(subject) {
        let record = share(sample, &peer, primary, &peer_uid).await?;
        if subject == "mail" {
            let (ops, _) = sample.engine.ops_after(0, 1000).await.map_err(text)?;
            let batch = engine::sync::OpBatch {
                from_organ: primary.to_owned(),
                ops: ops.into_iter().filter(|op| op.uid == record).collect(),
            };
            sample
                .engine
                .prepare_outgoing_mail(&peer_uid, Some(&record), &batch)
                .await
                .map_err(text)?;
        }
        values.push(format!("Record to inspect at recipient: {record}"));
        records.push(record);
    }
    if subject == "discovery" {
        let endpoint = wire.node_id().to_string();
        announce(
            sample,
            &peer,
            &wire,
            &endpoint,
            primary_wire.node_id().to_string(),
        )
        .await?;
        values.push(format!("Discovery service: {endpoint}"));
    }
    if matches!(subject, "conversations" | "calls") {
        let (conversation, thread) = sample
            .engine
            .start_conversation(&peer_uid, "Practice conversation")
            .await
            .map_err(text)?;
        sample
            .engine
            .send_message(
                &thread,
                "Practice peer",
                "Welcome to this disposable conversation.",
            )
            .await
            .map_err(text)?;
        records.extend([conversation, thread]);
    }
    if subject == "blob-sync" {
        sample
            .engine
            .initialize_blob_sync(&directory.join("blobs"))
            .await
            .map_err(text)?;
        peer.engine
            .initialize_blob_sync(&peer_path.join("blobs"))
            .await
            .map_err(text)?;
        let file = directory.join("blob-sample.txt");
        std::fs::write(
            &file,
            "A bundled practice file. These bytes are separate from Record text.",
        )
        .map_err(text)?;
        std::fs::write(
            peer_path.join("blob-sample.txt"),
            "A bundled practice file.",
        )
        .map_err(text)?;
        second
            .workers
            .push(Worker(cell::blob_sync::spawn(sample.clone())));
        second
            .workers
            .push(Worker(cell::blob_sync::spawn(peer.clone())));
        values.push(format!("File to send: {}", file.display()));
        values.push(format!("Receiving endpoint: {}", wire.node_id()));
    }
    records.push(
        create(
            sample,
            Action::CreateRecord {
                slug: Some("practice-values".into()),
                kind: nucleus::RecordKind::Plain,
                head: "Practice shared Organ: what to enter".into(),
                body: values.join("\n"),
                quantity: 0.0,
            },
            "The lesson's values were not confirmed.",
        )
        .await?,
    );
    Ok(())
}

/// One note of the sample is selected for sharing with the peer; the feed itself is left off for
/// the user to turn on, and the peer accepts what the sample sends. Answers the note's uid.
async fn share(
    sample: &cell::CellRuntime,
    peer: &cell::CellRuntime,
    primary: &str,
    peer_uid: &str,
) -> Result<String, String> {
    let record = create(
        sample,
        Action::CreateRecordDraft {
            draft: engine::record_creation::Draft {
                head: "A shared practice note".into(),
                body: "Only this prepared note is selected for sharing.".into(),
                ..Default::default()
            },
        },
        "The shared note was not confirmed.",
    )
    .await?;
    act(
        sample,
        Action::SetSyncPolicy {
            interval_secs: None,
            target: peer_uid.to_owned(),
            sync_out: true,
            sync_in: false,
        },
    )
    .await?;
    act(
        sample,
        Action::SetContactShare {
            target: peer_uid.to_owned(),
            protein: Some(json!({"source":"record","where":[{"uid_eq":record}]})),
        },
    )
    .await?;
    if !store::contact_share::picked(&sample.store.pool, peer_uid)
        .await
        .map_err(text)?
        .contains(&record)
    {
        return Err("The prepared sharing selection did not include its note.".into());
    }
    act(
        sample,
        Action::SetSyncPolicy {
            interval_secs: None,
            target: peer_uid.to_owned(),
            sync_out: false,
            sync_in: false,
        },
    )
    .await?;
    act(
        peer,
        Action::SetSyncPolicy {
            interval_secs: None,
            target: primary.to_owned(),
            sync_out: false,
            sync_in: true,
        },
    )
    .await?;
    Ok(record)
}

/// The peer's own directory and mailbox service, asked in process: while the peer publishes its
/// announcement to itself, nothing has to cross its endpoint.
struct LocalService {
    engine: Arc<engine::Engine>,
    endpoint: String,
    source: String,
}

impl engine::social::Network for LocalService {
    fn request<'life0, 'life1, 'async_trait>(
        &'life0 self,
        destination: &'life1 str,
        request: nucleus::social::PublicRequest,
    ) -> Pin<Box<dyn Future<Output = Result<Value, engine::EngineError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            if destination != self.endpoint {
                return Err(engine::EngineError::Forbidden(
                    "This prepared service has no external destinations.".into(),
                ));
            }
            self.engine
                .social_public_request(
                    &self.source,
                    destination,
                    request,
                    nucleus::execution::now().timestamp(),
                )
                .await
        })
    }
}

/// The peer runs a directory and a mailbox, publishes one announcement on it ("Practice bicycle
/// help"), and the sample saves that service as a place to search. `endpoint` is the peer's
/// endpoint, `source` the sample's.
async fn announce(
    sample: &cell::CellRuntime,
    peer: &cell::CellRuntime,
    wire: &Arc<engine::wire::Wire>,
    endpoint: &str,
    source: String,
) -> Result<(), String> {
    use nucleus::social::{Command, PostDraft, PostState, ServerChoice, ServiceSettings, Snippet};
    let social = |request| Action::Social { request };
    act(
        peer,
        social(Command::ConfigureServices {
            settings: ServiceSettings {
                directory: true,
                mailbox: true,
                ..Default::default()
            },
        }),
    )
    .await?;
    let saved = act(
        peer,
        social(Command::SaveDraft {
            record: None,
            source: None,
            draft: PostDraft {
                title: "Practice bicycle help".into(),
                text: "A prepared Contribution. No real announcement leaves this computer.".into(),
                destinations: vec![endpoint.to_owned()],
                ..Default::default()
            },
        }),
    )
    .await?
    .data
    .ok_or("The announcement draft was not confirmed.")?;
    let record = saved["record"]
        .as_str()
        .ok_or("The announcement Record is missing.")?
        .to_owned();
    act(
        peer,
        social(Command::PrepareReplyKeys {
            record: record.clone(),
            services: vec![endpoint.to_owned()],
        }),
    )
    .await?;
    let preview = act(
        peer,
        social(Command::Preview {
            record: record.clone(),
            state: PostState::Active,
        }),
    )
    .await?
    .data
    .ok_or("The publication preview is missing.")?;
    let document: Snippet = serde_json::from_value(preview["document"].clone()).map_err(text)?;
    let preview_hash = preview["preview_hash"]
        .as_str()
        .ok_or("The publication preview has no hash.")?
        .to_owned();
    act(
        peer,
        social(Command::Publish {
            record,
            preview_hash,
            document,
        }),
    )
    .await?;
    let local: Arc<dyn engine::social::Network> = Arc::new(LocalService {
        engine: peer.engine.clone(),
        endpoint: endpoint.to_owned(),
        source,
    });
    peer.engine.attach_social_network(local.clone());
    let published = publish(peer).await;
    peer.engine.attach_social_network(wire.clone());
    drop(local);
    published?;
    act(
        sample,
        social(Command::SaveServer {
            choice: ServerChoice {
                endpoint: endpoint.to_owned(),
                label: "Prepared local discovery service".into(),
                query: true,
                mailbox: true,
                ..Default::default()
            },
        }),
    )
    .await?;
    Ok(())
}

async fn publish(peer: &cell::CellRuntime) -> Result<(), String> {
    peer.engine
        .social_reconcile_private_admissions()
        .await
        .map_err(text)?;
    for _ in 0..4 {
        peer.engine.social_publish_once().await.map_err(text)?;
    }
    Ok(())
}

/// A Role that may read Records, a user with it, and one Record that user may see. Answers the
/// Record's uid.
async fn access(sample: &cell::CellRuntime) -> Result<String, String> {
    create(
        sample,
        Action::CreateRole {
            name: "practice-reader".into(),
        },
        "The Role was not confirmed.",
    )
    .await?;
    store::auth::ensure_permission(&sample.store.pool, "record", "read")
        .await
        .map_err(text)?;
    act(
        sample,
        Action::GrantPermission {
            role: "practice-reader".into(),
            permission: "record:read".into(),
        },
    )
    .await?;
    let user = create(
        sample,
        Action::CreateUser {
            username: "practice-reader".into(),
            name: "Practice reader".into(),
            password: nucleus::new_uid("practice-password"),
            role: "practice-reader".into(),
        },
        "The sample user was not confirmed.",
    )
    .await?;
    let record = create(
        sample,
        Action::CreateRecordDraft {
            draft: engine::record_creation::Draft {
                head: "Practice reader's sample".into(),
                ..Default::default()
            },
        },
        "The sample Record was not confirmed.",
    )
    .await?;
    act(
        sample,
        Action::GrantVisibility {
            subject_kind: "actor".into(),
            subject: Some(user),
            target: record.clone(),
        },
    )
    .await?;
    Ok(record)
}

/// A giver and a receiver with their signing keys (`practice-giver.key`, `practice-receiver.key`
/// in `path`), ten "Practice tokens", and the giver's proposal to donate one, which the receiver
/// accepted, checked and agreed to. The Cell is left signing as the giver. With `automation`, a
/// Rule that publishes the proposal. Answers the transfer, the giver, the stock and the Rule.
async fn transfer(
    sample: &cell::CellRuntime,
    path: &Path,
    automation: bool,
) -> Result<Vec<String>, String> {
    let engine = &sample.engine;
    let mut people = Vec::new();
    let mut signers = Vec::new();
    for (slug, name) in [
        ("practice-giver", "Practice giver"),
        ("practice-receiver", "Practice receiver"),
    ] {
        let uid = create(
            sample,
            Action::CreateRecord {
                slug: Some(slug.into()),
                kind: nucleus::RecordKind::Person,
                head: name.into(),
                body: String::new(),
                quantity: 1.0,
            },
            "The prepared Person was not confirmed.",
        )
        .await?;
        let signer = engine::trust::Signer::load_or_create(
            &path.join(format!("{slug}.key")),
            &uid,
            "instinct-person",
        )
        .map_err(text)?;
        people.push(uid);
        signers.push(signer);
    }
    let [giver, receiver] = <[String; 2]>::try_from(people)
        .map_err(|_| "The prepared Persons are incomplete.".to_owned())?;
    let [giver_key, receiver_key] = <[engine::trust::Signer; 2]>::try_from(signers)
        .map_err(|_| "The prepared signing keys are incomplete.".to_owned())?;
    let stock = create(
        sample,
        Action::CreateRecord {
            slug: Some("practice-stock".into()),
            kind: nucleus::RecordKind::Plain,
            head: "Practice tokens".into(),
            body: "A promise is different from a confirmed change.".into(),
            quantity: 10.0,
        },
        "The practice stock was not confirmed.",
    )
    .await?;
    engine.set_signer(giver_key.clone()).await.map_err(text)?;
    let promise = nucleus::new_uid("r");
    let draft: Action = serde_json::from_value(json!({
        "action":"create-transfer-draft",
        "request_id":nucleus::new_uid("instinct-transfer"),
        "creator":giver,
        "slug":"instinct-transfer",
        "head":"Prepared token donation",
        "agreement":"full",
        "visibility":"hidden",
        "reserve_default":"active",
        "require_confirmation":true,
        "invitees":[receiver],
        "promises":[{
            "uid":promise,
            "record":stock,
            "party":giver,
            "open":false,
            "delta":-1.0,
            "reuse_policy":"duplicate"
        }]
    }))
    .map_err(text)?;
    let proposal = create(sample, draft, "The prepared proposal was not confirmed.").await?;
    let invitation = store::transfers::invitations_for_transfer(&sample.store.pool, &proposal)
        .await
        .map_err(text)?
        .into_iter()
        .find(|invitation| invitation.addressed_person_uid == receiver)
        .ok_or("The prepared invitation is missing.")?;
    engine.set_signer(receiver_key).await.map_err(text)?;
    act(
        sample,
        Action::AcceptTransferInvitation {
            invitation: invitation.uid,
            expected_revision: revision(sample, &proposal).await?,
            request_id: nucleus::new_uid("instinct-accept"),
            transfer: Some(proposal.clone()),
            person: Some(receiver.clone()),
        },
    )
    .await?;
    let accepted = revision(sample, &proposal).await?;
    for level in [1, 2] {
        act(
            sample,
            Action::SetTransferAgreementLevel {
                transfer: proposal.clone(),
                expected_revision: accepted,
                request_id: nucleus::new_uid("instinct-agreement"),
                person: Some(receiver.clone()),
                level,
            },
        )
        .await?;
    }
    engine.set_signer(giver_key).await.map_err(text)?;
    let mut records = vec![proposal, giver, stock];
    if automation {
        records.push(
            create(
                sample,
                Action::SaveKarmaRule {
                    identity: Some(nucleus::karma::rule_field::RuleIdentity {
                        name: "Publish a prepared proposal".into(),
                        slug: "practice-transfer-rule".into(),
                    }),
                    rule: None,
                    expected_revision: None,
                    fields: [
                        "@practice-stock",
                        "< 0",
                        "@instinct-transfer: publish(@practice-giver)",
                    ]
                    .map(|source| {
                        nucleus::karma::rule_field::RuleFieldInput::Text {
                            source: source.into(),
                        }
                    }),
                    request_id: nucleus::new_uid("instinct-transfer-rule"),
                },
                "The publication Rule was not confirmed.",
            )
            .await?,
        );
    }
    Ok(records)
}

/// The transfer's revision, as the next change of it must name.
async fn revision(sample: &cell::CellRuntime, proposal: &str) -> Result<u64, String> {
    let row = store::transfers::get(&sample.store.pool, proposal)
        .await
        .map_err(text)?
        .ok_or("The proposal is missing.")?;
    u64::try_from(row.revision).map_err(text)
}

/// The note the folder-sync lesson exports, the saved selection that holds only that note, and
/// the folder `record-files` in `path` to export into. Answers the note and the selection.
async fn disk(sample: &cell::CellRuntime, path: &Path) -> Result<Vec<String>, String> {
    let record = create(
        sample,
        Action::CreateRecord {
            slug: Some("practice-disk-note".into()),
            kind: nucleus::RecordKind::Plain,
            head: "Practice disk note".into(),
            body: "This note was exported from the disposable practice Cell.".into(),
            quantity: 1.0,
        },
        "The sample note was not confirmed.",
    )
    .await?;
    let protein = create(
        sample,
        Action::SaveProtein {
            slug: "practice-file-selection".into(),
            head: "Only the practice disk note".into(),
            ast: json!({"source":"record","where":[{"all":[{"kind_eq":"plain"},{"text_contains":"Practice disk note"}]}]}),
        },
        "The sample selection was not confirmed.",
    )
    .await?;
    std::fs::create_dir_all(path.join("record-files")).map_err(text)?;
    Ok(vec![record, protein])
}
