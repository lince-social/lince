//! Compare static extension metadata with the handler before publishing it.
//! No registry lock crosses an await. A dropped lease wins a racing publish.
use super::{Intent, Lease, Owner, Registry};
use async_trait::async_trait;
use nucleus::geist::extension::{Declaration,Kind};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

struct Registered {
    inner: Arc<dyn Owner>,
    declaration: Arc<Declaration>,
}

fn valid_event_guard(reply: &Value) -> bool {
    let Some(names) = reply["events"].as_array() else { return false };
    let mut seen = std::collections::BTreeSet::new();
    !names.is_empty() && names.len() <= 256
        && reply.get("incarnation").or_else(||reply.get("instance"))
            .is_none_or(|value| !value.is_null() && value.as_str().is_none_or(|s|!s.trim().is_empty()))
        && names.iter().all(|v| v.as_str().is_some_and(|s|
            !s.trim().is_empty() && s.len() <= 128 && !s.contains(char::is_control) && seen.insert(s)))
        && nucleus::json::encoded_len(reply).is_ok_and(|n| n <= 64 << 10)
}

#[async_trait]
impl Owner for Registered {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String> {
        let declaration = &self.declaration;
        let output = match &intent {
            Intent::Read(call) => Some(declaration.accepts(call, false)?),
            Intent::Apply { call, .. } => Some(declaration.accepts(call, true)?),
            Intent::Check(call) => {
                let member = declaration.accepts(call, true)?;
                let mut reply = self.inner.handle(actor, intent).await?;
                if !reply.is_object() || reply.get("guard").is_none() || !reply["review"].is_boolean() {
                    return Err("Owner omitted the review decision or guard".into());
                }
                if member.review { reply["review"] = Value::Bool(true); }
                return Ok(reply);
            }
            Intent::Describe(name) => {
                let name = name.clone();
                let mut result = self.inner.handle(actor, intent).await?;
                if let Some(name) = name {
                    let member = declaration.members.iter().find(|m| m.member == name)
                        .ok_or("Undeclared owner operation")?;
                    if !result.is_object() { return Err("Invalid member description".into()); }
                    result["contract"] = serde_json::to_value(member).map_err(|e| e.to_string())?;
                } else {
                    declaration.reconcile(&result, actor.is_some())?;
                    // Preserve the owner's visibility filter and any live
                    // templates. Never insert an unoffered operation.
                    for item in result["members"].as_array_mut().ok_or("Missing members")? {
                        let address = nucleus::geist::Catalogue::address(
                            &declaration.owner, u64::from(declaration.version), item,
                        ).ok_or("Invalid extension member")?;
                        let member = declaration.members.iter().find(|m| m.member == address.member)
                            .ok_or("Member withdrawn")?;
                        if item.is_string() { *item = serde_json::json!({"member":member.member}); }
                        item["contract"] = serde_json::to_value(member).map_err(|e| e.to_string())?;
                    }
                }
                return Ok(result);
            }
            Intent::Release(_) | Intent::Discover(_) => None,
        };
        let result = self.inner.handle(actor, intent).await?;
        if let Some(member) = output
            && !(match member.kind {
                Kind::Event => valid_event_guard(&result),
                _ => member.output.as_ref().map_or_else(|| result.is_null(), |f| f.domain.accepts(&result)),
            })
        {
            // In particular an invalid acknowledgement cannot be committed as success.
            return Err("Unexpected extension readback or action receipt".into());
        }
        Ok(result)
    }
}

async fn prepare(owner: Arc<dyn Owner>, declaration: Declaration) -> Result<Registered, String> {
    declaration.validate()?;
    let offer = tokio::time::timeout(Duration::from_secs(5), owner.handle(None, Intent::Describe(None)))
        .await.map_err(|_| "Extension description timed out")??;
    declaration.reconcile(&offer, false)?;
    Ok(Registered { inner: owner, declaration: Arc::new(declaration) })
}

impl Registry {
    /// New providers should use this method. Older native providers remain
    /// callable through attach and can be classified by the local operator.
    pub async fn attach_declared(
        &self, declaration: Declaration, owner: Arc<dyn Owner>,
    ) -> Result<Lease, String> {
        let registered = prepare(owner, declaration).await?;
        let contract = registered.declaration.clone();
        self.attach_with(contract.owner.clone(), Arc::new(registered), Some(contract))
    }

    pub async fn register_declaration(
        &self, instance: &str, declaration: Declaration,
    ) -> Result<String, String> {
        declaration.validate()?;
        let (current, client) = self.attachment(&declaration.owner)?;
        if instance != current { return Err("Extension attachment changed".into()); }
        let registered = prepare(client, declaration).await?;
        let mut owners = self.owners.write().unwrap_or_else(|p| p.into_inner());
        let attachment = owners.get_mut(&registered.declaration.owner)
            .filter(|a| a.instance == instance && a.declaration.is_none())
            .ok_or("Extension replaced, retired or already classified")?;
        attachment.declaration = Some(registered.declaration.clone());
        attachment.client = Arc::new(registered);
        // Existing checks and events cannot acquire a stronger contract.
        // Preserve the provider lease separately so its Drop still retires it.
        attachment.instance = nucleus::new_uid("owner");
        Ok(attachment.instance.clone())
    }

    pub fn declaration(&self, owner: &str, instance: &str) -> Result<Option<Arc<Declaration>>, String> {
        self.owners.read().unwrap_or_else(|p| p.into_inner()).get(owner)
            .filter(|a| a.instance == instance)
            .map(|a| a.declaration.clone())
            .ok_or_else(|| "Extension attachment changed".into())
    }

    /// Withdrawal retires the handler too. It never re-enables the original
    /// unclassified callback. The native provider must explicitly reattach.
    pub fn withdraw_declaration(&self, name: &str, instance: &str) -> Result<(), String> {
        let mut owners = self.owners.write().unwrap_or_else(|p| p.into_inner());
        if !owners.get(name).is_some_and(|a| a.instance == instance && a.declaration.is_some()) {
            return Err("No matching registered extension".into());
        }
        let old = owners.remove(name);
        drop(owners);
        drop(old);
        Ok(())
    }
}
