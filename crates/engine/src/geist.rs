//! The engine knows the portable requests and locally attached clients. The
//! running Cell installs a supervisor. No model provider is linked here.
use crate::{Engine, EngineError};
mod declaration;
use async_trait::async_trait;
use nucleus::geist::{Call, Request, Revision};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock, RwLock, Weak},
};

#[async_trait]
pub trait Host: Send + Sync {
    fn listens(&self, _subject:&str) -> bool { false }
    async fn dispatch_event(&self, _engine: &Engine, _event: NativeEvent) -> Result<Value,String> {
        Err("Native behavior events are unavailable".into())
    }

    async fn request(
        &self,
        engine: &Engine,
        actor: Option<&str>,
        request: Request,
    ) -> Result<Value, String>;
}

/// A UI or plugin supplies a bounded mailbox here. A Check may report a
/// required confirmation. Only Apply and Release may change owner state.
#[derive(Clone, Debug)]
pub enum Intent {
    Describe(Option<String>),
    Discover(Value),
    Read(Call),
    Check(Call),
    Apply {
        call: Call,
        guard: Value,
        binding: Revision,
        ticket: String,
        expires_at_ms: i64,
    },
    Release(Revision),
}

#[async_trait]
pub trait Owner: Send + Sync {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String>;
}

struct Attachment {
    lease: String,
    instance: String,
    client: Arc<dyn Owner>,
    declaration: Option<Arc<nucleus::geist::extension::Declaration>>,
}

type Owners = RwLock<BTreeMap<String, Attachment>>;

#[derive(Default)]
pub struct Registry {
    host: OnceLock<Arc<dyn Host>>,
    owners: Arc<Owners>,
}

/// Drop the lease when closing this client. Outstanding requests keep their
/// old sender and cannot be redirected to a new incarnation.
pub struct Lease {
    owners: Weak<Owners>,
    key: String,
    instance: String,
}

/// Not serializable. Only the owner holding the current registry lease can
/// establish a channel, and dropping the lease also revokes queued events.
#[derive(Clone)]
pub struct Emitter {
    owners: Weak<Owners>,
    key: String,
    instance: String,
}

pub struct NativeEvent {
    pub source: Call,
    pub instance: String,
    pub guard: Value,
    pub name: String,
    pub payload: Value,
    pub occurrence: String,
    /// The subscription must predate capture on this process. Wall clock
    /// adjustments or two enabled epochs in one millisecond are immaterial.
    pub captured: std::time::Instant,
    pub at_ms: i64,
    /// Optional owner-supplied upper bound, in the Cell clock.
    pub expires_at_ms: Option<i64>,
}

tokio::task_local! {
    static HELD_PRESS: String;
}

/// Ambient only during dispatch from a native press. It is never a
/// serialized request field or inherited by a new task.
pub fn current_press() -> Option<String> {
    HELD_PRESS.try_with(Clone::clone).ok()
}

impl NativeEvent {
    pub async fn while_pressed<F: std::future::Future>(&self, action:F) -> Result<F::Output,String> {
        if self.source.owner!="desktop" || self.source.member!="event" || self.name!="pressed" {
            return Err("A held operation requires a native press".into());
        }
        Ok(HELD_PRESS.scope(self.occurrence.clone(),action).await)
    }
}

impl Lease {
    pub fn emitter(&self) -> Emitter {
        Emitter { owners: self.owners.clone(), key: self.key.clone(), instance: self.instance.clone() }
    }
}

impl Emitter {
    fn current_instance(&self) -> Option<String> {
        let owners = self.owners.upgrade()?;
        let guard = owners.read().unwrap_or_else(|p| p.into_inner());
        guard.get(&self.key).filter(|a| a.lease == self.instance).map(|a| a.instance.clone())
    }
    pub fn listens(&self, engine:&Engine, subject:&str) -> bool {
        self.owners.ptr_eq(&Arc::downgrade(&engine.behaviors.owners))
            && engine.behaviors.host.get().is_some_and(|host| host.listens(subject))
    }
    pub fn capture(&self, source: Call, guard: Value, name: &str, payload: Value)
        -> Result<NativeEvent,String> {
        let captured = std::time::Instant::now();
        if source.owner != self.key || name.len() > 128 || name.is_empty() ||
            nucleus::json::encoded_len(&(&source,&guard,&payload)).map_err(|e|e.to_string())? > 64 << 10 {
            return Err("Invalid native event".into());
        }
        source.validate()?;
        let instance = self.current_instance().ok_or("Gesture source retired")?;
        Ok(NativeEvent { source, guard, instance, name:name.into(), payload, captured,
            occurrence:nucleus::new_uid("gesture"), at_ms:nucleus::execution::now().timestamp_millis(), expires_at_ms:None })
    }

    pub async fn deliver(&self, engine: &Engine, event: NativeEvent) -> Result<Value,String> {
        if !self.owners.ptr_eq(&Arc::downgrade(&engine.behaviors.owners)) ||
            event.source.owner != self.key || self.current_instance().as_ref() != Some(&event.instance) {
            return Err("Gesture source retired".into());
        }
        let host = engine.behaviors.host.get().ok_or("Geist is not running")?;
        host.dispatch_event(engine,event).await
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(owners) = self.owners.upgrade() {
            let mut guard = owners.write().unwrap_or_else(|p| p.into_inner());
            if guard
                .get(&self.key)
                .is_some_and(|owner| owner.lease == self.instance)
            {
                let old = guard.remove(&self.key);
                drop(guard);
                drop(old);
            }
        }
    }
}

impl Registry {
    pub fn attach(&self, name: String, owner: Arc<dyn Owner>) -> Result<Lease, String> {
        self.attach_with(name, owner, None)
    }

    fn attach_with(
        &self, name: String, owner: Arc<dyn Owner>,
        declaration: Option<Arc<nucleus::geist::extension::Declaration>>,
    ) -> Result<Lease, String> {
        if name.len() > 200
            || name.trim().is_empty()
            || name.contains(char::is_control)
            || matches!(
                name.as_str(),
                "engine" | "protein" | "laboratory" | "geist" | "native"
            )
        {
            return Err("Invalid or reserved owner name".into());
        }
        let mut owners = self.owners.write().unwrap_or_else(|p| p.into_inner());
        if owners.contains_key(&name) {
            return Err(format!("Owner {name} is already attached"));
        }
        let lease = Lease {
            owners: Arc::downgrade(&self.owners),
            key: name.clone(),
            instance: nucleus::new_uid("owner"),
        };
        owners.insert(
            name,
            Attachment {
                lease: lease.instance.clone(),
                instance: lease.instance.clone(),
                client: owner,
                declaration,
            },
        );
        Ok(lease)
    }

    pub fn names(&self) -> Vec<String> {
        self.owners
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .cloned()
            .collect()
    }

    pub fn owner(&self, key: &str) -> Result<Arc<dyn Owner>, String> {
        self.owners
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .map(|a| a.client.clone())
            .ok_or_else(|| format!("Unavailable owner {key}"))
    }

    /// Snapshot a live identity and its handler under the same lock. Even a
    /// reattached copy of the very same Arc must not inherit pending work.
    pub fn attachment(&self, key: &str) -> Result<(String, Arc<dyn Owner>), String> {
        self.owners
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .map(|a| (a.instance.clone(), a.client.clone()))
            .ok_or_else(|| format!("Unavailable owner {key}"))
    }
}

impl Engine {
    pub fn install_geist(&self, host: Arc<dyn Host>) -> Result<(), String> {
        self.behaviors
            .host
            .set(host)
            .map_err(|_| "Geist already installed".to_owned())
    }

    /// Actor None belongs to the trusted local operator. Remote surfaces
    /// supply the authenticated user, never an identity from the request.
    pub async fn geist(&self, actor: Option<&str>, request: Request) -> Result<Value, EngineError> {
        if matches!(&request, Request::RegisterOwner { .. } | Request::WithdrawOwner { .. })
            && (actor.is_some() || crate::operation_origin::is_fiote())
        {
            return Err(EngineError::Forbidden("Only the direct operator can manage owner registrations".into()));
        }
        self.require_permission(actor, "record:read").await?;
        let host = self
            .behaviors
            .host
            .get()
            .ok_or_else(|| EngineError::Consequence("Geist host is not running".into()))?;
        if crate::operation_origin::is_fiote() {
            self.check_assistant_inputs(host.as_ref(), actor, &request)
                .await?;
        }
        host.request(self, actor, request)
            .await
            .map_err(EngineError::Consequence)
    }

    // Laboratory tasks are extensible JSON. Enforce indirect reads and
    // provider choices here too, including calls from another saved policy.
    async fn check_assistant_inputs(
        &self,
        host: &dyn Host,
        actor: Option<&str>,
        request: &Request,
    ) -> Result<(), EngineError> {
        match request {
            Request::Model { task } => {
                if let Some(runtime) = task.get("infer_artifact")
                    && !matches!(
                        serde_json::from_value::<nucleus::geist::Runtime>(runtime.clone())?,
                        nucleus::geist::Runtime::Model { .. }
                    )
                {
                    return Err(EngineError::Forbidden(
                        "Invoke an approved binding to use an external provider".into(),
                    ));
                }
            }
            Request::Train { operation, .. } => {
                let Some(rows) = operation
                    .pointer("/Prepare/demonstrations")
                    .and_then(Value::as_array)
                else {
                    return Ok(());
                };
                let mut checked = std::collections::BTreeSet::new();
                for row in rows {
                    let binding: Revision = serde_json::from_value(row["binding"].clone())?;
                    if !checked.insert((binding.uid.clone(), binding.revision)) {
                        continue;
                    }
                    if checked.len() > 256 {
                        return Err(EngineError::Forbidden(
                            "Choose up to 256 demonstration sources per request".into(),
                        ));
                    }
                    // Inspect uses the same revision, principal and conversation
                    // authorization as Replay, before any private trace is read.
                    host.request(self, actor, Request::Inspect { binding })
                        .await
                        .map_err(EngineError::Forbidden)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl crate::actions::Action {
    /// The operator can review proposed changes. Executing one under the
    /// assistant's ambient login would allow it to grant itself more access.
    pub(crate) fn changes_operator_grants(&self) -> bool {
        matches!(
            self,
            Self::GrantPermission { .. }
                | Self::RevokePermission { .. }
                | Self::CreateRole { .. }
                | Self::DeleteRole { .. }
                | Self::RenameRole { .. }
                | Self::CreateUser { .. }
                | Self::DeleteUser { .. }
                | Self::UpdateUser { .. }
                | Self::AssignRole { .. }
                | Self::AssignRoles { .. }
                | Self::SetRolePolicy { .. }
                | Self::SetRoleReadRules { .. }
                | Self::SetPersonReadFilter { .. }
                | Self::SetPersonStanding { .. }
                | Self::GrantOrganLogin { .. }
                | Self::RevokeOrganLogin { .. }
                | Self::RootKeyExport { .. }
                | Self::RootKeyDetach { .. }
                | Self::RosterEnrolToken
                | Self::ConfigureFiote { .. }
                | Self::SetCellConfig { .. }
                | Self::RosterSetKarmaExecution { .. }
                | Self::SetKarmaExecution { .. }
                | Self::DesignateKarmaExecutor { .. }
        ) || matches!(self, Self::Identity { request } if request.is_mutation())
            || matches!(self, Self::SetExtension {namespace, ..} if namespace.starts_with("lince.fiote"))
    }

    pub fn behavior_permission(&self) -> Option<&'static str> {
        Engine::generic_write_permission(self)
    }

    /// New operations remain available for proposals. Automatic application
    /// also requires a bounded local effect or an explicit owner policy.
    pub fn requires_behavior_review(&self) -> bool {
        if self.observes_state() {
            return false;
        }
        use crate::actions::Action;
        match self {
            Action::Canvas { request, .. } => {
                request.is_mutation() && !matches!(request, nucleus::canvas::Request::Mutate { .. })
            }
            Action::SetQuantity { .. }
            | Action::SetQuantityExact { .. }
            | Action::AddQuantity { .. }
            | Action::AddQuantityExact { .. }
            | Action::AddQuantityGroupExact { .. }
            | Action::PresentComponent { .. }
            | Action::TransitionRecord { .. }
            | Action::CreateRecord { .. }
            | Action::SetRecordStockLimit { .. } => false,
            _ => true,
        }
    }
}
