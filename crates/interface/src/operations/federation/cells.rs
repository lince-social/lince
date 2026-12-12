//! Two local, individually signed Cells. Only the bounded replicas and drafts
//! live in the desktop. The source log and request receipts live on each Cell.
use super::*;
use crate::driver::furnish_room::live::Setup;
use cell::{Cell, ClientMessage, ServerMessage};
use engine::{actions::Action, record_creation::Draft};
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use std::{path::Path, sync::Arc};
use tokio::sync::mpsc;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
type Result<T> = std::result::Result<T, String>;

struct Authority {
    actor: String,
    role: i64,
    proof: String,
    token: u64,
    grant: Grant,
}
struct SourceCell {
    cell: Cell,
    organ: Organ,
    online: bool,
    principals: BTreeMap<Principal, Authority>,
    sequence: u64,
}

struct Client {
    replica: Session,
    proof: String,
    connection: cell::Session,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Header {
    seq: u64,
    key: String,
    actor: String,
    fields: BTreeMap<String, String>,
}

impl SourceCell {
    async fn open(dir: &Path, organ: Organ) -> Result<Self> {
        let key = engine::trust::load_or_create_secret(&dir.join("organ.key")).map_err(err)?;
        let execution = nucleus::execution::Execution::new(
            engine::trust::load_or_create_secret(&dir.join("clock.key")).map_err(err)?,
            nucleus::execution::now().timestamp_millis(),
        )
        .map_err(err)?;
        let store = store::Store::open(&format!("sqlite://{}", dir.join("source.db").display()))
            .await
            .map_err(err)?;
        let cell = Cell::isolated(store, &execution, key).await.map_err(err)?;
        Ok(Self {
            cell,
            organ,
            online: true,
            principals: BTreeMap::new(),
            sequence: 0,
        })
    }

    async fn issue(&mut self, principal: Principal, grant: Grant) -> Result<Client> {
        let pool = &self.cell.runtime().store.pool;
        let actor = store::records::create(
            pool,
            store::records::NewRecord {
                slug: None,
                kind: nucleus::RecordKind::Person,
                head: match principal {
                    Principal::Ana => "Ana",
                    Principal::Fiote => "Fiote",
                },
                body: "",
                quantity: store::exact::zero(),
            },
        )
        .await
        .map_err(err)?
        .uid;
        let role = store::auth::ensure_role(pool, &actor).await.map_err(err)?;
        for key in ["read", "create"] {
            if key == "create" && grant.propose.is_empty() {
                continue;
            }
            let permission = store::auth::ensure_permission(pool, "record", key)
                .await
                .map_err(err)?;
            store::auth::grant(pool, role, permission)
                .await
                .map_err(err)?;
        }
        store::auth::set_user_role(pool, &actor, role)
            .await
            .map_err(err)?;
        let proof = nucleus::new_uid("session");
        let token = nucleus::execution::uuid().as_u128() as u64;
        let connection = self.cell.session(proof.clone(), Some(actor.clone()));
        self.principals.insert(
            principal,
            Authority {
                actor,
                role,
                proof: proof.clone(),
                token,
                grant,
            },
        );
        Ok(Client {
            replica: Session::open(Credential {
                organ: self.organ,
                principal,
                token,
            }),
            connection,
            proof,
        })
    }

    fn authority(&self, client: &Client) -> Result<&Authority> {
        let auth = self
            .principals
            .get(&client.replica.credential.principal)
            .ok_or_else(|| err(Refusal::Credential))?;
        if client.replica.organ != self.organ
            || client.replica.credential.organ != self.organ
            || client.replica.credential.token != auth.token
            || client.proof != auth.proof
            || client.connection.connection_id() != auth.proof
        {
            return Err(err(Refusal::Credential));
        }
        Ok(auth)
    }

    async fn revoke(&mut self, client: &mut Client) -> Result<()> {
        self.authority(client)?;
        if client.replica.credential.principal != Principal::Fiote {
            return Err(err(Refusal::Credential));
        }
        let auth = self
            .principals
            .get_mut(&Principal::Fiote)
            .ok_or("No home delegation")?;
        let pool = &self.cell.runtime().store.pool;
        // Positions live in the event body. A narrower local subscription alone
        // would still allow another Protein query to recover them. Withdraw the
        // dedicated home role atomically, leaving the replica's own receipts.
        let access = store::auth::person_access(pool, &auth.actor)
            .await
            .map_err(err)?
            .ok_or("No home delegation")?;
        if let Some(role) = access.role_id {
            if role != auth.role {
                return Err("The home delegation changed".into());
            }
            store::auth::compare_and_set_role(pool, &auth.actor, None, access.revision)
                .await
                .map_err(err)?;
        }
        auth.grant.propose.clear();
        auth.grant.fields.clear();
        auth.grant.epoch += 1;
        // Drop every subscription with the old projection before the next refresh.
        client.connection = self
            .cell
            .session(auth.proof.clone(), Some(auth.actor.clone()));
        client.replica.rows.clear();
        // Unsent furniture proposals also carry precise positions. Receipts
        // contain only the accepted request identities and may be retained.
        client.replica.drafts.clear();
        client.replica.window = Window::default();
        Ok(())
    }

    async fn refresh(&self, client: &mut Client) -> Result<()> {
        let grant = &self.authority(client)?.grant;
        client.replica.reachable = self.online;
        if !self.online || grant.fields.is_empty() {
            return Ok(());
        }
        let mut fields = vec!["head".into()];
        if grant.fields.contains("position") {
            fields.push("body".into())
        }
        let query = protein::Protein {
            source: protein::Source::Record,
            filter: vec![protein::Predicate::QuantityLt(store::exact::zero())],
            fields: Some(fields),
            include: Default::default(),
            aggregate: None,
            order: vec![],
            limit: None,
        };
        let id = nucleus::new_uid("events");
        let replies = client
            .connection
            .handle(ClientMessage::Subscribe {
                id: id.clone(),
                protein: query,
            })
            .await;
        client
            .connection
            .handle(ClientMessage::Unsubscribe { id })
            .await;
        let mut events = Vec::new();
        let mut received = false;
        for response in replies {
            match response {
                ServerMessage::Snapshot { rows, .. } => {
                    received = true;
                    for row in rows.iter() {
                        let header: Header = serde_json::from_str(
                            row["head"].as_str().ok_or("Missing event header")?,
                        )
                        .map_err(err)?;
                        if Organ::of(&header.key) != Some(self.organ) {
                            return Err(err(Refusal::NoOrgan));
                        }
                        let mut fields = BTreeMap::new();
                        for &name in &grant.fields {
                            let value = if name == "position" {
                                row["body"].as_str()
                            } else {
                                header.fields.get(name).map(String::as_str)
                            };
                            if let Some(value) = value.filter(|v| !v.is_empty()) {
                                fields.insert(name, value.into());
                            }
                        }
                        events.push(Event {
                            organ: self.organ,
                            key: header.key,
                            seq: header.seq,
                            fields,
                        });
                    }
                }
                ServerMessage::Error { message, .. } => return Err(message),
                _ => {}
            }
        }
        if !received {
            return Err("No Protein snapshot".into());
        }
        events.sort_by_key(|event| event.seq);
        client.replica.rows.clear();
        client.replica.window = Window::default();
        client.replica.deliver(&events);
        Ok(())
    }

    async fn submit(&mut self, client: &mut Client, change: Mutation) -> Result<String> {
        let auth = self.authority(client)?;
        if Organ::of(&change.key) != Some(self.organ)
            || !auth.grant.may_propose(&change.key)
            || change
                .fields
                .keys()
                .any(|key| !auth.grant.fields.contains(key))
        {
            return Err(err(Refusal::NotPermitted));
        }
        if !self.online {
            client.replica.reachable = false;
            if !client.replica.drafts.contains(&change) {
                client.replica.drafts.push(change.clone());
            }
            return Ok(format!("{} remains a draft", change.request));
        }
        let pool = &self.cell.runtime().store.pool;
        let previous = store::records::get(pool, &change.request)
            .await
            .map_err(err)?;
        let seq = if let Some(prior) = previous {
            let header: Header = serde_json::from_str(&prior.head).map_err(err)?;
            if header.actor != auth.actor {
                return Err(err(Refusal::Credential));
            }
            header.seq
        } else {
            self.sequence + 1
        };
        let header = Header {
            seq,
            key: change.key.clone(),
            actor: auth.actor.clone(),
            fields: change
                .fields
                .iter()
                .filter(|(k, _)| **k != "position")
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        };
        // A Record draft carries the original request UID. The engine checks
        // the whole payload on replay and returns its persisted creation receipt.
        let draft = Draft {
            uid: change.request.clone(),
            head: serde_json::to_string(&header).map_err(err)?,
            body: change.fields.get("position").cloned().unwrap_or_default(),
            quantity: "-1".into(),
            ..Default::default()
        };
        let receipt = self
            .cell
            .engine()
            .act(
                Action::CreateRecordDraft { draft },
                Some(auth.actor.clone()),
            )
            .await
            .map_err(err)?
            .created
            .ok_or("Missing creation receipt")?;
        if receipt != change.request {
            return Err("Receipt identity changed".into());
        }
        // Authorship puts a record in visible_targets even without a rule. Once
        // another reader has an explicit grant, Protein requires a matching rule
        // for the author too. Check the stored grants so retries stay idempotent.
        let rules = store::visibility::rules_for_target(pool, &receipt)
            .await
            .map_err(err)?;
        for actor in self.principals.values() {
            if actor.grant.fields.is_empty() {
                continue;
            }
            if !rules.iter().any(|rule| {
                rule.subject_kind == "actor"
                    && rule.subject_uid.as_ref() == Some(&actor.actor)
                    && rule.field.is_none()
                    && rule.grant_level == "visible"
            }) {
                store::visibility::grant(pool, "actor", Some(&actor.actor), &receipt)
                    .await
                    .map_err(err)?;
            }
        }
        self.sequence = self.sequence.max(seq);
        let actor = client.replica.credential.principal;
        let accepted = Receipt {
            organ: self.organ,
            request: receipt.clone(),
            actor,
            seq,
        };
        client.replica.drafts.retain(|d| d.request != receipt);
        if !client.replica.receipts.contains(&accepted) {
            client.replica.receipts.push(accepted)
        }
        Ok(format!(
            "{} #{seq} · {actor:?} · {receipt}",
            self.organ.name()
        ))
    }
}

enum Command {
    Furnish(String),
    Move,
    Disconnect,
    File,
    Revoke,
    Reconnect,
    Retry,
    Credential,
}

struct Desktop {
    home: SourceCell,
    city: SourceCell,
    ana: Client,
    agent: Client,
    roads: Client,
    repair: Mutation,
    backend: crate::scene_doc::network::Backend,
}

impl Desktop {
    async fn new(
        home: &Path,
        city: &Path,
        backend: crate::scene_doc::network::Backend,
    ) -> Result<Self> {
        let mut home = SourceCell::open(home, Organ::Home).await?;
        let mut city = SourceCell::open(city, Organ::City).await?;
        let ana = home
            .issue(Principal::Ana, Grant::new(&HOME_FIELDS, &["home/"]))
            .await?;
        let narrowed = home
            .authority(&ana)?
            .grant
            .narrowed(&["item", "room", "position"], &["home/furniture/"]);
        let agent = home.issue(Principal::Fiote, narrowed).await?;
        let roads = city
            .issue(Principal::Ana, Grant::new(&CITY_PUBLIC, &["city/request/"]))
            .await?;
        let repair = mutation(
            &nucleus::new_uid("r"),
            "city/request/ramp",
            &[("category", "Kerb ramp"), ("status", "Repair requested")],
        );
        Ok(Self {
            home,
            city,
            ana,
            agent,
            roads,
            repair,
            backend,
        })
    }
    async fn apply(&mut self, command: Command) -> Result<String> {
        match command {
            Command::Credential => self
                .home
                .authority(&self.roads)
                .map(|_| "City credential admitted".into()),
            Command::Disconnect => {
                self.city.online = false;
                Ok("City offline".into())
            }
            Command::Reconnect => {
                self.city.online = true;
                Ok("Reconnected. No drafts sent.".into())
            }
            Command::File => self.city.submit(&mut self.roads, self.repair.clone()).await,
            Command::Retry => {
                if self.roads.replica.drafts.is_empty() && self.roads.replica.receipts.is_empty() {
                    return Err("File the request first".into());
                }
                self.city.submit(&mut self.roads, self.repair.clone()).await
            }
            Command::Revoke => {
                self.home.revoke(&mut self.agent).await?;
                Ok("Fiote home access revoked. Its receipts are retained.".into())
            }
            Command::Move => {
                self.home
                    .submit(
                        &mut self.ana,
                        mutation(
                            &nucleus::new_uid("r"),
                            "home/furniture/table",
                            &[
                                ("item", "table"),
                                ("position", "by the window"),
                                ("room", "living"),
                            ],
                        ),
                    )
                    .await
            }
            Command::Furnish(thread) => {
                if self.home.authority(&self.agent)?.grant.propose.is_empty() {
                    return Err(err(Refusal::NotPermitted));
                }
                let (_, host) = self.backend.provider()?;
                let model = host.workspace_model(&thread).await?;
                let response=host.workspace_reply(&model,"Place a sofa and a table in a 4 by 5 m room. Return only JSON with sofa and table, each an array of two numbers X and Z in metres.",&[]).await?;
                let layout: BTreeMap<String, [f64; 2]> =
                    serde_json::from_str(&response).map_err(err)?;
                if layout.len() != 2
                    || !layout.contains_key("table")
                    || !layout.contains_key("sofa")
                    || layout
                        .values()
                        .any(|[x, z]| !(0.0..=4.).contains(x) || !(0.0..=5.).contains(z))
                {
                    return Err("Invalid furnishing proposal".into());
                }
                let mut receipts = Vec::new();
                for (piece, at) in layout {
                    receipts.push(
                        self.home
                            .submit(
                                &mut self.agent,
                                mutation(
                                    &nucleus::new_uid("r"),
                                    &format!("home/furniture/{piece}"),
                                    &[
                                        ("item", &piece),
                                        ("position", &format!("{at:?} m")),
                                        ("room", "living"),
                                    ],
                                ),
                            )
                            .await?,
                    );
                }
                Ok(receipts.join("\n"))
            }
        }
    }
    async fn render(&mut self, message: String) -> Result<String> {
        self.home.refresh(&mut self.ana).await?;
        self.home.refresh(&mut self.agent).await?;
        self.city.refresh(&mut self.roads).await?;
        let (view, _) = page(
            &[&self.ana.replica, &self.roads.replica],
            &Cursor::default(),
            32,
        );
        let mut report = format!(
            "{message}\n{} · city drafts {} · receipts {}\nFiote home receipts {} · precise positions visible {}",
            view.badge(),
            self.roads.replica.drafts.len(),
            self.roads.replica.receipts.len(),
            self.agent.replica.receipts.len(),
            self.agent
                .replica
                .rows
                .values()
                .filter(|r| r.fields.contains_key("position"))
                .count()
        );
        for row in view.rows {
            report.push_str(&format!("\n{} · {:?}", row.key, row.fields));
        }
        Ok(report)
    }
}

pub(crate) fn show(w: &mut World, page: NodeIdx) {
    let Some(setup) = w.ext::<Setup>() else {
        return;
    };
    let Some(handle) = setup.0.runtime() else {
        return;
    };
    let backend = setup.0.clone();
    let (tx, mut rx) = mpsc::channel(8);
    let status = w.signal(Arc::<str>::from("Opening two isolated Cells…"));
    let poster = w.poster();
    handle.spawn(async move {
        let notify = |text: String| {
            poster.post(move |w| {
                if w.peek(status).is_some() {
                    w.set(status, text.into());
                }
            })
        };
        let start = async {
            let home = tempfile::tempdir().map_err(err)?;
            let city = tempfile::tempdir().map_err(err)?;
            let desktop = Desktop::new(home.path(), city.path(), backend).await?;
            Ok::<_, String>((home, city, desktop))
        }
        .await;
        let (_home, _city, mut desktop) = match start {
            Ok(value) => value,
            Err(error) => {
                notify(error);
                return;
            }
        };
        notify("Two Cells ready. Each has its own signing key and database.".into());
        while let Some(action) = rx.recv().await {
            let message = desktop.apply(action).await.unwrap_or_else(|e| e);
            notify(desktop.render(message).await.unwrap_or_else(|e| e));
        }
        desktop.home.cell.shutdown().await;
        desktop.city.cell.shutdown().await;
    });
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Two temporary Cells. Closing this panel discards both sources and any unsent draft. Furnishing sends a 4 × 5 m room description to the selected model.",
    );
    let fill = || LayoutStyle::default().w(Sizing::Fill(1.));
    let thread = look::input(w, page, fill(), "Fiote conversation UID", "", 64);
    let ask = tx.clone();
    look::button(w, page, "Ask Fiote to furnish home", move |w| {
        let _ = ask.try_send(Command::Furnish(look::field_text(w, thread)));
    });
    let button = |w: &mut World, name: &str, f: fn() -> Command| {
        let tx = tx.clone();
        look::button(w, page, name, move |w| {
            if tx.try_send(f()).is_err() {
                w.set(status, "The Cells are busy or unavailable".into());
            }
        });
    };
    button(w, "Disconnect city", || Command::Disconnect);
    button(w, "File kerb ramp repair", || Command::File);
    button(w, "Move home table by hand", || Command::Move);
    button(w, "Revoke Fiote home grant", || Command::Revoke);
    button(w, "Reconnect city", || Command::Reconnect);
    button(w, "Retry same repair request", || Command::Retry);
    button(w, "Present city credential to home", || Command::Credential);
    look::value_label(
        w,
        page,
        fill(),
        look::BODY,
        look::INK,
        "Federation",
        move |w| w.get(status),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn separate_cells_revoke_positions_and_retry_the_same_city_request_explicitly() {
        let home = tempfile::tempdir().unwrap();
        let city = tempfile::tempdir().unwrap();
        let mut d = Desktop::new(home.path(), city.path(), Default::default())
            .await
            .unwrap();
        for key in ["organ.key", "clock.key"] {
            assert_ne!(
                std::fs::read(home.path().join(key)).unwrap(),
                std::fs::read(city.path().join(key)).unwrap()
            );
        }
        assert_ne!(
            d.ana.connection.connection_id(),
            d.roads.connection.connection_id()
        );
        assert!(d.apply(Command::Credential).await.is_err());
        assert!(d.home.refresh(&mut d.roads).await.is_err());
        std::mem::swap(
            &mut d.ana.replica.credential,
            &mut d.roads.replica.credential,
        );
        assert!(d.home.authority(&d.ana).is_err());
        std::mem::swap(
            &mut d.ana.replica.credential,
            &mut d.roads.replica.credential,
        );

        d.apply(Command::Disconnect).await.unwrap();
        d.apply(Command::File).await.unwrap();
        d.apply(Command::File).await.unwrap();
        assert_eq!(d.roads.replica.drafts, [d.repair.clone()]);
        let sofa = || {
            mutation(
                &nucleus::new_uid("r"),
                "home/furniture/sofa",
                &[
                    ("item", "sofa"),
                    ("position", "[1,2] m"),
                    ("room", "living"),
                ],
            )
        };
        d.home.submit(&mut d.agent, sofa()).await.unwrap();
        d.apply(Command::Move).await.unwrap();
        d.render(String::new()).await.unwrap();
        let positions = &d.agent.replica.rows;
        assert_eq!(positions.len(), 2, "the agent sees both authors' furniture");
        assert_eq!(d.ana.replica.rows, *positions);
        assert_eq!(
            positions["home/furniture/sofa"].fields["position"],
            "[1,2] m"
        );
        assert_eq!(
            positions["home/furniture/table"].fields["position"],
            "by the window"
        );
        let receipts = d.agent.replica.receipts.clone();
        assert_eq!(receipts.len(), 1);
        d.home.online = false;
        d.home.submit(&mut d.agent, sofa()).await.unwrap();
        assert_eq!(d.agent.replica.drafts.len(), 1);
        d.home.online = true;
        d.apply(Command::Revoke).await.unwrap();
        d.render(String::new()).await.unwrap();
        assert!(d.agent.replica.rows.is_empty() && d.agent.replica.drafts.is_empty());
        assert_eq!(d.agent.replica.receipts, receipts);
        assert!(d.home.submit(&mut d.agent, sofa()).await.is_err());
        assert!(d.ana.replica.rows.contains_key("home/furniture/sofa"));
        let auth = d.home.authority(&d.agent).unwrap();
        let access = store::auth::person_access(&d.home.cell.runtime().store.pool, &auth.actor)
            .await
            .unwrap()
            .unwrap();
        assert!(access.role_id.is_none());

        d.apply(Command::Reconnect).await.unwrap();
        d.render(String::new()).await.unwrap();
        assert_eq!(d.city.sequence, 0);
        assert!(d.roads.replica.receipts.is_empty() && d.roads.replica.rows.is_empty());
        assert_eq!(d.roads.replica.drafts, [d.repair.clone()]);
        let first = d.apply(Command::Retry).await.unwrap();
        assert_eq!(d.apply(Command::Retry).await.unwrap(), first);
        d.render(String::new()).await.unwrap();
        assert_eq!(d.city.sequence, 1);
        let rules = store::visibility::rules_for_target(
            &d.city.cell.runtime().store.pool,
            &d.repair.request,
        )
        .await
        .unwrap();
        let reader = &d.city.authority(&d.roads).unwrap().actor;
        assert_eq!(
            rules
                .iter()
                .filter(|r| r.subject_kind == "actor"
                    && r.subject_uid.as_ref() == Some(reader)
                    && r.field.is_none()
                    && r.grant_level == "visible")
                .count(),
            1
        );
        assert_eq!(d.roads.replica.receipts.len(), 1);
        assert_eq!(d.roads.replica.receipts[0].request, d.repair.request);
        assert!(d.roads.replica.drafts.is_empty());
        assert_eq!(d.roads.replica.rows.len(), 1);
        assert!(d.roads.replica.rows.contains_key(&d.repair.key));
        d.home.cell.shutdown().await;
        d.city.cell.shutdown().await;
    }
}
