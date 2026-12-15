//! Local installations may accept an additional specific Rule revision.
//! Changing the Rule does not grant the new revision the same access.
use super::*;
use nucleus::karma::{Consequence, GeistBinding, GeistOperation, GeistInput, rule_field::RuleFieldInput};

fn targets(rule:&store::recurrence::Recurrence, id:&Revision) -> bool {
    rule.consequences.iter().any(|effect| matches!(effect,
        Consequence::InvokeGeist { binding } if binding.uid == id.uid && binding.revision == id.revision))
}

impl Context<'_> {
    async fn readable_rule(&self, rule:&store::recurrence::Recurrence) -> Result<(),String> {
        if rule.actor_uid.as_deref() != self.actor { return Err("Rule belongs to another principal".into()); }
        if let Some(condition) = &rule.condition {
            self.engine.karma_condition_records(condition.parsed().map_err(error)?,self.actor)
                .await.map_err(error)?;
        }
        self.engine.refuse_unreadable_karma_inputs(self.actor,std::slice::from_ref(&rule.record_uid))
            .await.map_err(error)
    }

    pub(super) async fn uses(&self,id:&Revision) -> Result<Value,String> {
        let h = self.store.get(id)?;
        let mut rows = vec![];
        let mut signals = Fields::new();
        let producers = store::sqlx::query_as::<_,(String,String)>(
            "SELECT s.record_uid,s.source FROM signal s JOIN record r ON s.record_uid=r.uid
            WHERE s.actor_uid IS ? AND s.source_kind='geist' AND r.deleted_at IS NULL")
            .bind(self.actor).fetch_all(&self.engine.store.pool).await.map_err(error)?;
        for (uid, encoded) in producers {
            let Ok(producer) = serde_json::from_str::<karma_geist::Producer>(&encoded) else {continue};
            if producer.uid==id.uid && producer.revision==id.revision
                && self.engine.refuse_unreadable_karma_inputs(self.actor,std::slice::from_ref(&uid)).await.is_ok() {
                signals.insert(uid, producer);
            }
        }
        for rule in store::recurrence::all(&self.engine.store.pool).await.map_err(error)? {
            let mut operands = vec![];
            if let Some(condition)=rule.condition.as_ref().and_then(|c|c.parsed().ok()) {
                for token in condition.reads_ref() {
                    if !matches!(token.func.as_str(),"query_geist"|"signal"|"signal_available") { continue; }
                    let Ok(Some(uid))=store::records::resolve_uid(&self.engine.store.pool,&token.slug).await else {continue};
                    if signals.contains_key(&uid) {
                        operands.push(json!({"reading":token.func,"signal":uid}));
                    }
                }
            }
            if !targets(&rule,id) && operands.is_empty() && !h.rules.contains_key(&rule.uid) &&
                !h.draft.karma.contains(&rule.uid) { continue; }
            if self.readable_rule(&rule).await.is_err() { continue; }
            rows.push(json!({"rule":rule.uid,"revision":rule.revision, "target":rule.record_uid,
                "condition":rule.condition.as_ref().map(|c|&c.source),"paused":rule.is_paused(),
                "consequence":targets(&rule,id),"operands":operands,
                "allowed":h.draft.karma.contains(&rule.uid)||h.rules.get(&rule.uid)==Some(&rule.revision)}));
        }
        Ok(json!({"binding":id,"rules":rows,"signals":signals,"status":h.status,"pending":h.pending}))
    }

    pub(super) async fn link_rule(&self,id:&Revision,uid:&str,revision:i64,allow:bool) -> Result<Value,String> {
        self.engine.require_permission(self.actor,"karma:update").await.map_err(error)?;
        if allow {
            let rule = store::recurrence::get(&self.engine.store.pool,uid).await.map_err(error)?
                .ok_or("Choose a saved Rule")?;
            self.readable_rule(&rule).await?;
            if rule.revision != revision || rule.is_paused() {
                return Err("The Rule changed or is paused".into());
            }
        }
        let _lock = self.store.lock(&id.uid)?;
        let mut h = self.store.get(id)?;
        if h.draft.karma.contains(&uid.to_owned()) {
            return Err("This Rule is in the shared definition. Edit its grant there".into());
        }
        if allow {
            if h.pending.is_some() || h.rules.len() >= 256 {
                return Err("Finish pending work and choose at most 256 Rule links".into());
            }
            h.rules.insert(uid.into(),revision);
        } else {
            if h.rules.get(uid) != Some(&revision) { return Err("Unknown Rule grant".into()); }
            h.rules.remove(uid);
            self.store.withdraw(&mut h)?;
            let pending = h.pending.take();
            h.invalidate(Status::Paused)?;
            h.pending = pending;
        }
        self.store.save(&h)?;
        if !allow {
            self.retire(id);
            self.host.reschedule(self.actor,id);
            owners::release(self.engine,self.actor,&h).await?;
        }
        Ok(json!({"binding":id,"rule":uid,"revision":revision,"allowed":allow,"status":h.status}))
    }

    pub(super) async fn create_rule(&self,id:Revision,condition:String,threshold:String,target:String,
        operation:GeistOperation,review:bool,ticket:String,inputs:Fields<GeistInput>) -> Result<Value,String> {
        let head = self.store.get(&id)?;
        if target.trim().is_empty() || target.chars().any(char::is_whitespace) || target.contains(':') {
            return Err("Choose a Record slug or UID".into());
        }
        self.engine.require_permission(self.actor,"karma:update").await.map_err(error)?;
        let binding = GeistBinding { uid:id.uid.clone(), revision:id.revision, operation, review, inputs,
            budget_ms:head.draft.budget_ms, epoch:None, signal:None };
        binding.validate()?;
        let effect = format!("@{}: geist({})",target.trim_start_matches('@'),serde_json::to_string(&binding).map_err(error)?);
        let fields = [condition,threshold,effect].map(|source|RuleFieldInput::Text {source});
        let saved = self.engine.act(engine::actions::Action::SaveKarmaRule {
            rule:None, identity:None, expected_revision:None, fields,request_id:ticket,
        },self.actor.map(str::to_owned)).await.map_err(error)?;
        let uid = saved.created.ok_or("Missing Rule identity")?;
        let rule = store::recurrence::get(&self.engine.store.pool,&uid).await.map_err(error)?.ok_or("Rule removed")?;
        if !targets(&rule,&id) { return Err("The existing Rule belongs to another binding".into()); }
        self.link_rule(&id,&uid,rule.revision,true).await
    }
}

impl Context<'_> {
    pub(super) async fn output_signal(
        &self, binding:Revision, slug:String, head:String, ttl_ms:u32, minimum_confidence_ppm:u32,
        unit:Option<String>, mut draft:Option<Box<Draft>>, output:Option<String>, arguments:Fields<GeistInput>,
    ) -> Result<Value,String> {
        use nucleus::karma::GeistSignal;
        let original = self.store.get(&binding)?;
        if output.is_some() && !arguments.is_empty() {
            return Err("Only fresh Condition calculations receive the current Rule's readings".into());
        }
        let mut producer = karma_geist::Producer {
            uid:binding.uid.clone(), revision:binding.revision, budget_ms:original.draft.budget_ms,
            ttl_ms, minimum_confidence_ppm, unit:unit.clone(), arguments,
        };
        match (&mut draft, &output) {
            (Some(candidate),Some(name)) => {
                let Runtime::Graph(g) = &mut candidate.runtime else {
                    return Err("Choose a named result from the connection list".into());
                };
                if g.signals.contains_key(name) {
                    return Err("This output already has a destination".into());
                }
                g.signals.insert(name.clone(),GeistSignal {
                    uid:nucleus::new_uid("r"), unit, ttl_ms, minimum_confidence_ppm,
                });
                candidate.validate()?;
                producer.budget_ms = candidate.budget_ms;
                producer.revision = binding.revision.checked_add(1).ok_or("Revision exhausted")?;
            }
            (None,None) => {
                let d = &original.draft;
                let pure = match &d.runtime {
                    Runtime::Rule | Runtime::Model {..} => true,
                    Runtime::Graph(g) => g.retain && g.signals.is_empty() && g.trigger.is_none() && g.channel.is_none()
                        && g.nodes.values().all(|n|n.processor.observation_only()),
                    _ => false,
                };
                if !pure || d.result.is_none() || !d.actions.is_empty() || !d.initial.is_empty() ||
                    !d.memory.is_empty() || !original.model.is_empty() {
                    return Err("Use a retained stateless calculation with only a numeric result".into());
                }
                exact_result(d,unit.as_deref())?;
            }
            _ => return Err("Select both a graph draft and output, or use the saved result".into()),
        }
        let _lock = self.store.lock(&binding.uid)?;
        self.store.get(&binding)?;
        let uid = self.engine.act(engine::actions::Action::CreateSignal {
            head,slug:slug.clone(),source_kind:"geist".into(),
            source:serde_json::to_string(&producer).map_err(error)?,schedule:String::new(),
        }, self.actor.map(str::to_owned)).await.map_err(error)?.created.ok_or("Missing Signal UID")?;
        let expression = if let (Some(candidate),Some(name)) = (draft.as_mut(),&output) {
            if let Runtime::Graph(g) = &mut candidate.runtime {
                g.signals.get_mut(name).ok_or("Unknown result")?.uid.clone_from(&uid);
            }
            format!("signal(@{slug})")
        } else { format!("query_geist(@{slug})") };
        Ok(json!({"binding":binding, "signal":uid, "condition":expression, "draft":draft,
            "requires_update":output.is_some(),"producer":producer,"activation_granted":false}))
    }
}


/// Direct API calls must obey the same projection restrictions as the editor.
/// The legacy reader has its own historical conversion policy.
pub(super) fn exact_result(d:&Draft, unit:Option<&str>)->Result<(),String> {
    let Runtime::Graph(g)=&d.runtime else {return Ok(())};
    let Some(nucleus::geist::Expr::Read(path))=&d.result else {
        return Err("Select one named exact result for this operand".into());
    };
    let field=path.strip_prefix("/model/").and_then(|name|g.exports.get(name))
        .and_then(|p|g.nodes.get(&p.node)?.outputs.get(&p.port))
        .ok_or("Map a single graph output to the result")?;
    if !matches!(field.domain,nucleus::geist::Domain::Decimal{..} |
        nucleus::geist::Domain::DecimalText{..} | nucleus::geist::Domain::Integer{..} |
        nucleus::geist::Domain::Unsigned{..}) || field.unit.as_deref().filter(|u|*u!="1")!=unit {
        return Err("Set an exact decimal conversion and matching unit before creating a reading".into());
    }
    Ok(())
}
