//! The engine knows the portable requests and locally attached clients. The
//! running Cell installs a supervisor. No model provider is linked here.
use crate::{Engine, EngineError};
use async_trait::async_trait;
use nucleus::geist::{Call, Request, Revision};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock, RwLock, Weak},
};

#[async_trait]
pub trait Host: Send + Sync {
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

type Owners = RwLock<BTreeMap<String, Arc<dyn Owner>>>;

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
    current: Weak<dyn Owner>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(owners) = self.owners.upgrade() {
            let mut guard = owners.write().unwrap_or_else(|p| p.into_inner());
            if guard
                .get(&self.key)
                .is_some_and(|owner| Weak::ptr_eq(&Arc::downgrade(owner), &self.current))
            {
                guard.remove(&self.key);
            }
        }
    }
}

impl Registry {
    pub fn attach(&self, name: String, owner: Arc<dyn Owner>) -> Result<Lease, String> {
        if name.len() > 200
            || name.trim().is_empty()
            || name.contains(char::is_control)
            || matches!(name.as_str(), "engine" | "protein" | "laboratory" | "geist")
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
            current: Arc::downgrade(&owner),
        };
        owners.insert(name, owner);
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
            .cloned()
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
        self.require_permission(actor, "record:read").await?;
        self.behaviors
            .host
            .get()
            .ok_or_else(|| EngineError::Consequence("Geist host is not running".into()))?
            .request(self, actor, request)
            .await
            .map_err(EngineError::Consequence)
    }
}

impl crate::actions::Action {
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
