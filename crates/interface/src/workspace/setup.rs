use engine::file_grants::{FileGrants, Grant, GrantToken};
use lince_scene::{Pid, Scene, SceneOp, Value};
use nucleus::canvas::{Receipt, Request};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

const KEY: &str = "workspace.setup-bindings";
const CHANGED: &str = "The setup changed. Preview it again.";

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Baseline {
    pub key: String,
    pub bindings: BTreeMap<String, [u8; 32]>,
}

#[derive(Clone)]
pub(super) struct Plan {
    pub approvals: Approvals,
    pub active: u64,
    pub before: Option<Baseline>,
    pub after: Baseline,
}

struct Approved {
    request: Request,
    active: u64,
    before: Option<Baseline>,
    after: Baseline,
    grants: FileGrants,
    token: GrantToken,
    grant: Grant,
}

#[derive(Default)]
struct Store {
    revision: Option<u64>,
    saved: BTreeMap<u64, Value>,
    pending: Option<Arc<Approved>>,
}

#[derive(Clone, Default)]
pub(crate) struct Approvals(Arc<Mutex<Store>>);

impl std::fmt::Debug for Approvals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Approvals")
    }
}

pub(super) struct Permit(Approvals, Arc<Approved>);

pub(crate) struct Save {
    pub operation: SceneOp,
    pub live: Box<dyn FnOnce() -> bool + Send>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Ok(mut store) = self.0.0.lock()
            && store
                .pending
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &self.1))
        {
            store.pending = None;
        }
    }
}

impl Plan {
    pub(super) fn approve(
        &self,
        request: &Request,
        grants: &FileGrants,
        token: GrantToken,
        grant: Grant,
    ) -> Result<Permit, String> {
        let approval = Arc::new(Approved {
            request: request.clone(),
            active: self.active,
            before: self.before.clone(),
            after: self.after.clone(),
            grants: grants.clone(),
            token,
            grant,
        });
        let mut store = self.approvals.0.lock().map_err(|_| CHANGED)?;
        if store.pending.is_some() {
            return Err("Wait for the previous workspace setup to finish.".into());
        }
        store.pending = Some(approval.clone());
        Ok(Permit(self.approvals.clone(), approval))
    }
}

fn decode(value: &Value) -> Result<Baseline, String> {
    let Value::Bytes(bytes) = value else {
        return Err(CHANGED.into());
    };
    serde_json::from_slice(bytes).map_err(|_| CHANGED.into())
}

impl Approvals {
    pub(crate) fn observe(&self, scene: &Scene, spaces: &BTreeMap<u64, Pid>, revision: u64) {
        if let Ok(mut store) = self.0.lock() {
            store.revision = Some(revision);
            store.saved = spaces
                .iter()
                .filter_map(|(&space, &pid)| {
                    Some((space, scene.settings.get(&(pid, KEY.into()))?.clone()))
                })
                .collect();
        }
    }

    pub(super) fn baseline(
        &self,
        revision: u64,
        active: u64,
        key: &str,
    ) -> Result<Option<Baseline>, String> {
        let store = self.0.lock().map_err(|_| CHANGED)?;
        if store.revision != Some(revision) {
            return Err(CHANGED.into());
        }
        let mut found = None;
        for (&workspace, value) in &store.saved {
            let item = decode(value)?;
            if item.key == key {
                if workspace != active {
                    return Err(
                        "Open this template’s existing workspace to preview a refresh.".into(),
                    );
                }
                found = Some(item);
            }
        }
        Ok(found)
    }

    pub(crate) fn record(
        &self,
        scene: &Scene,
        spaces: &BTreeMap<u64, Pid>,
        active: u64,
        request: &Request,
        receipt: &Receipt,
    ) -> Result<Option<Save>, String> {
        let store = self.0.lock().map_err(|_| CHANGED)?;
        let Some(approved) = &store.pending else {
            return Ok(None);
        };
        let Request::Mutate { request_id, .. } = &approved.request else {
            return Err(CHANGED.into());
        };
        if *request_id != receipt.request_id {
            return Ok(None);
        }
        let workspace = receipt.workspace.ok_or(CHANGED)?;
        let &pid = spaces.get(&workspace).ok_or(CHANGED)?;
        if request != &approved.request
            || approved.active != active
            || approved.grants.grant(approved.token).as_ref() != Some(&approved.grant)
            || approved.before.is_some() != (workspace == active)
            || scene
                .settings
                .get(&(pid, KEY.into()))
                .map(decode)
                .transpose()?
                != approved.before
            || lince_journal::temporary::is(scene, pid)
        {
            return Err(CHANGED.into());
        }
        let value = serde_json::to_vec(&approved.after).map_err(|e| e.to_string())?;
        let active = Arc::downgrade(approved);
        Ok(Some(Save {
            operation: SceneOp::Setting {
                pid,
                key: KEY.into(),
                value: Some(Value::Bytes(value.into())),
            },
            live: Box::new(move || {
                active
                    .upgrade()
                    .is_some_and(|p| p.grants.grant(p.token).as_ref() == Some(&p.grant))
            }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::file_grants::{Mode, Origin, Scope};
    use lince_scene::{NewWorkspace, Workspace};
    use nucleus::canvas::{Mutation, Persistence};

    #[test]
    fn only_an_approved_live_setup_can_save_private_bindings() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let grants = FileGrants::default();
        let token = grants
            .mint(file.path(), Mode::Read, Scope::File, Origin::Picked, false)
            .unwrap();
        let grant = grants.grant(token).unwrap();
        let pid = Pid::generate();
        let mut scene = Scene::new();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: Workspace::new(pid, "Desk", 0),
                settings: vec![],
            })))
            .unwrap();
        let spaces = BTreeMap::from([(2, pid)]);
        let id = nucleus::new_uid("request");
        let request = Request::Mutate {
            request_id: id.clone(),
            expected_revision: 0,
            mutation: Mutation::CreateWorkspace {
                name: "Desk".into(),
            },
        };
        let receipt = Receipt {
            request_id: id,
            revision: 1,
            workspace: Some(2),
            affected_count: 0,
            affected_placements: vec![],
            persistence: Persistence::Applied,
        };
        let approvals = Approvals::default();
        let plan = Plan {
            active: 1,
            approvals: approvals.clone(),
            after: Baseline {
                key: nucleus::new_uid("request"),
                bindings: BTreeMap::from([(nucleus::new_uid("placement"), [99; 32])]),
            },
            before: None,
        };
        let record = |scene: &Scene, active: u64, request: &Request| {
            approvals.record(scene, &spaces, active, request, &receipt)
        };
        assert!(record(&scene, 1, &request).unwrap().is_none());
        let permit = plan
            .approve(&request, &grants, token, grant.clone())
            .unwrap();
        assert!(record(&scene, 1, &Request::Registry).is_err());
        assert!(record(&scene, 3, &request).is_err());
        let cancelled = record(&scene, 1, &request).unwrap().unwrap();
        drop(permit);
        assert!(!(cancelled.live)());
        let _permit = plan.approve(&request, &grants, token, grant).unwrap();
        let saved = record(&scene, 1, &request).unwrap().unwrap();
        let revoked = record(&scene, 1, &request).unwrap().unwrap();
        assert!((saved.live)());
        scene.apply(&saved.operation).unwrap();
        assert!(record(&scene, 1, &request).is_err());
        grants.revoke(token);
        assert!(!(revoked.live)());
        let recovered = Approvals::default();
        recovered.observe(&scene, &spaces, 1);
        assert!(recovered.baseline(0, 2, &plan.after.key).is_err());
        assert!(recovered.baseline(1, 1, &plan.after.key).is_err());
        assert!(recovered.baseline(1, 2, &plan.after.key).unwrap() == Some(plan.after.clone()));
        let (_, data) = crate::canvas_host::checkpoint::record_for_test(&scene, pid).unwrap();
        let source = data.render().unwrap();
        assert!(!source.contains(KEY));
        assert!(!source.contains(&plan.after.key));
        assert!(!source.contains(plan.after.bindings.keys().next().unwrap()));
    }
}
