//! Check declarations before a Rule is admitted and at dispatch. Resolve all
//! units in one read, without running a Command, provider or owner callback.
use super::{Engine, EngineError, Producer, invalid};
use nucleus::karma::{Carry, Consequence, Consequences};
use store::recurrence::RuleCondition;
use std::collections::{BTreeMap,BTreeSet};

impl Engine {
    pub(crate) async fn check_projection_units(&self, target:&str, consequences:&Consequences,
        condition:&RuleCondition, actor:Option<&str>) -> Result<(),EngineError> {
        let parsed=condition.parsed().map_err(|e|invalid(e.to_string()))?;
        let reads=parsed.reads_ref();
        if !reads.iter().any(|t|matches!(t.func.as_str(),"signal"|"signal_available"|"query_geist")) {
            return Ok(());
        }
        let carry = condition.carry == Carry::Value && consequences.iter().any(|c| matches!(c,
            Consequence::SetQuantity {value:None} | Consequence::AddQuantity {delta:None}));
        let mut names=reads.iter().filter(|t|matches!(t.func.as_str(),
            "quantity"|"signal"|"signal_available"|"query_geist"|"sum"|"sum_pos"|"sum_neg"|"query_command"))
            .map(|t|t.slug.as_str()).collect::<BTreeSet<_>>();
        if carry {names.insert(target);}
        type Declaration=(String,String,Option<String>,Option<String>,Option<String>);
        let rows:Vec<Declaration>=store::sqlx::query_as(
            "SELECT n.value,r.uid,r.unit_uid,s.source_kind,
                    CASE WHEN s.source_kind='geist' AND s.actor_uid IS ? THEN s.source END
               FROM json_each(?) n JOIN record r ON (r.uid=n.value OR r.slug=n.value)
               LEFT JOIN signal s ON s.record_uid=r.uid WHERE r.deleted_at IS NULL")
            .bind(actor).bind(serde_json::to_string(&names)?).fetch_all(&self.store.pool).await?;
        let mut units=BTreeMap::new();
        let mut has_projection=false;
        for (name,uid,unit,kind,source) in rows {
            if reads.iter().any(|t| t.slug==name && matches!(t.func.as_str(),
                "query_geist"|"signal_available"|"signal")) {
                let fresh=reads.iter().any(|t|t.slug==name && t.func=="query_geist");
                if fresh {
                    let producer=Producer::parse(source.as_deref().ok_or_else(||
                        invalid("Choose a behavior Signal authorized for fresh calculation"))?)?;
                    let binding=producer.bind(&uid);
                    crate::karma_history::validate_geist_arguments(&binding,Some(condition))?;
                    for (arg,input) in &binding.inputs {
                        if let nucleus::karma::GeistInput::Reading{function,reference,window_seconds}=input {
                            let reference=crate::karma_history::bound_reference(&condition.bindings,function,reference);
                            if !reads.iter().take_while(|t|t.func!="query_geist" || t.slug!=name)
                                .any(|t|t.func==*function && t.slug==reference && t.dur_secs==*window_seconds) {
                                return Err(invalid(format!("Read {arg} before asking for this calculation")));
                            }
                        }
                    }
                    self.authorize_geist_signal(actor,&binding).await?;
                }
                has_projection |= kind.as_deref()==Some("geist");
                if kind.is_none() && reads.iter().any(|t|t.slug==name && t.func=="signal_available") {
                    return Err(invalid("Choose a Signal for the availability test"));
                }
            }
            if units.insert(name,unit).is_some() {return Err(invalid("Ambiguous Record identity"));}
        }
        // Keep all legacy calculations under their original reading rules.
        if !has_projection {return Ok(());}
        if !names.iter().all(|name|units.contains_key(*name)) {
            return Err(invalid("A projection or Carry destination is no longer available"));
        }
        let destination=carry.then(||units[target].clone());
        parsed.check_projection_units(|key| match key.func.as_str() {
            "quantity"|"signal"|"query_geist"|"sum"|"sum_pos"|"sum_neg"|"query_command" =>
                units.get(&key.slug).cloned().flatten(),
            "hours_since_fact"=>Some("hours".into()),
            "distance"=>Some("distance".into()),
            _=>None,
        },destination).map_err(invalid)
    }
}
