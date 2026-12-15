//! A role constrains existing owner calls. The same declaration is used for a
//! manual trial, a scheduled decision and a mounted native event.
use super::{Call, Domain, Draft, Fields, graph::{self, Graph}};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub owner: String,
    pub kind: String,
    pub members: Vec<String>,
    pub maximum: u16,
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub actions: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Trigger {
    pub source: String,
    pub event: String,
    pub max_age_ms: u32,
    #[serde(default)]
    pub fields: Fields<Domain>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub domain: Domain,
    #[serde(default)]
    pub boundary: StateBoundary,
    #[serde(default)]
    pub reset_on_resume: bool,
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Serialize,Deserialize,JsonSchema)]
#[serde(rename_all="kebab-case",deny_unknown_fields)]
pub enum StateBoundary {
    #[default]
    Observation,
    Inference,
    Effect { action:usize },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub key: String,
    pub actions: Vec<usize>,
    pub atomic: bool,
    pub lifetime: Lifetime,
    #[serde(default)]
    pub retry_unapplied: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all="kebab-case",deny_unknown_fields)]
pub enum Lifetime {
    Once,
    /// Private motion only. Release the current preview when the originating
    /// button is released, loses focus, or is replaced.
    Held,
    Sequence { duration_ms: u32 },
    Renew { max_age_ms: u32 },
}

impl Graph {
    pub fn held(&self) -> bool {
        self.groups.iter().any(|group|matches!(group.lifetime,Lifetime::Held))
    }

    pub(super) fn validate_owners(&self, draft: &Draft) -> Result<(),String> {
        let key = |s: &str| !s.trim().is_empty() && s.len() <= 256 && !s.contains(char::is_control);
        if self.parent.as_deref().is_some_and(|s| !key(s)) { return Err("Invalid parent revision".into()); }
        if let Some(trigger) = &self.trigger {
            let call = draft.reads.get(&trigger.source).ok_or("Missing trigger source")?;
            if draft.wake.is_some() || matches!(call.owner.as_str(), "engine" | "protein" | "laboratory" | "geist")
                || call.owner=="desktop" && !matches!(call.member.as_str(), "event" | "area-event")
                || call.subject.is_empty() || !key(&trigger.event) || trigger.max_age_ms == 0
                || trigger.max_age_ms > draft.budget_ms || trigger.fields.len() > 128
                || trigger.fields.iter().any(|(k,v)| !key(k) || v.validate().is_err()) {
                return Err("Use one native event source, declared fields and a bounded deadline".into());
            }
            if draft.actions.iter().any(|a| a.call.owner == call.owner && a.call.subject == call.subject
                && a.call.part == call.part && matches!(a.call.member.as_str(),"activate"|"press"|"set")) {
                return Err("A native control cannot trigger its own activation".into());
            }
        }
        if !self.state.keys().eq(draft.initial.keys()) || self.state.iter().any(|(k,v)|
            v.domain.validate().is_err() || !v.domain.accepts(&draft.initial[k])
            || matches!(v.boundary,StateBoundary::Effect{action} if action>=draft.actions.len()))
            || draft.memory.keys().any(|k| !self.state.contains_key(k)) {
            return Err("Every state update needs a declared type and initial value".into());
        }
        let mut reads = BTreeSet::new();
        let mut actions = BTreeSet::new();
        let mut total = 0usize;
        for (name, role) in &self.roles {
            total = total.saturating_add(role.members.len());
            if !key(name) || !key(&role.owner) || !key(&role.kind) || role.members.is_empty()
                || role.maximum > 4096 || role.members.len() > usize::from(role.maximum) || total > 4096
                || role.members.iter().any(|member| !key(member))
                || role.members.iter().collect::<BTreeSet<_>>().len() != role.members.len() {
                return Err(format!("Invalid, repeated or oversized role {name}"));
            }
            let fits = |c:&Call| c.owner == role.owner && role.members.contains(&c.subject);
            for k in &role.reads {
                if !reads.insert(k) || !draft.reads.get(k).is_some_and(fits) {
                    return Err(format!("Unresolved {name} reading {k}"));
                }
            }
            for i in &role.actions {
                if !actions.insert(*i) || !draft.actions.get(*i).is_some_and(|a|fits(&a.call)) {
                    return Err(format!("Unresolved {name} target {i}"));
                }
            }
        }
        if !self.roles.is_empty() && (reads.len()!=draft.reads.len() || actions.len()!=draft.actions.len()) {
            return Err("Map every owner operation to one role".into());
        }
        let mut next = 0usize;
        let mut names = BTreeSet::new();
        for group in &self.groups {
            if !key(&group.key) || !names.insert(&group.key) || group.actions.is_empty() {
                return Err("Action groups need unique names and at least one operation".into());
            }
            if group.atomic && group.actions.len() > 1 {
                return Err("Use one shared native transaction for an atomic group".into());
            }
            for &index in &group.actions {
                if index != next || index >= draft.actions.len() { return Err("Invalid group order".into()); }
                next += 1;
                let call = &draft.actions[index].call;
                if matches!(group.lifetime, Lifetime::Sequence { .. } | Lifetime::Held)
                    && draft.actions[index].slots.keys().any(|path|
                        matches!(path.as_str(),"/duration_ns"|"/periods"|"/period_ns")) {
                    return Err("Pin the duration to the motion reservation".into());
                }
                match group.lifetime {
                    Lifetime::Once => (),
                    Lifetime::Held => {
                        let pressed = self.trigger.as_ref().is_some_and(|t|
                            t.event=="pressed" && draft.reads.get(&t.source)
                                .is_some_and(|s|s.owner=="desktop" && s.member=="event" && !s.part.is_empty()));
                        let span = match call.member.as_str() {
                            "bench/target" => call.args["duration_ns"].as_u64(),
                            "bench/motion" => call.args["period_ns"].as_u64()
                                .and_then(|n|n.checked_mul(call.args["periods"].as_u64()?)),
                            _ => None
                        };
                        if !pressed || call.owner!="desktop" || draft.actions.len()!=1
                            || draft.actions[index].review || group.retry_unapplied
                            || span.is_none_or(|ns|!(1..=60_000_000_000).contains(&ns)) {
                            return Err("Use Pressed with one private motion or rail target of at most 60 seconds. Held gestures cannot wait for review or retry".into());
                        }
                    }
                    Lifetime::Sequence { duration_ms } if duration_ms > 0 && call.member == "bench/target"
                        && call.args["duration_ns"].as_u64()
                            .is_some_and(|ns| ns>0 && ns<=u64::from(duration_ms)*1_000_000) => (),
                    Lifetime::Sequence { duration_ms } if duration_ms > 0 && call.member == "bench/motion"
                        && call.args["period_ns"].as_u64().and_then(|ns|ns.checked_mul(call.args["periods"].as_u64()?))
                            .is_some_and(|ns| ns <= u64::from(duration_ms)*1_000_000) => (),
                    Lifetime::Renew { max_age_ms } if draft.wake.as_ref().is_some_and(|w| w.period_ms <= max_age_ms)
                        && call.args["max_age_ms"].as_u64()==Some(u64::from(max_age_ms)) => (),
                    _ => return Err(format!("Unsupported lifetime for {}",call.member)),
                }
            }
        }
        if !self.groups.is_empty() && next != draft.actions.len() { return Err("Ungrouped action".into()); }
        Ok(())
    }

    pub fn role_revision(&self, role: &str, members: Vec<String>, draft: &Draft) -> Result<Draft,String> {
        let mut next = draft.clone();
        let mut graph = self.clone();
        let scope = graph.roles.get_mut(role).ok_or("Unknown role")?;
        if members.len() != scope.members.len() { return Err("Resolve the new membership before switching".into()); }
        let remap = |c: &mut Call| -> Result<(),String> {
            let i = scope.members.iter().position(|old|old==&c.subject).ok_or("Retired role member")?;
            c.subject.clone_from(&members[i]);
            Ok(())
        };
        for name in &scope.reads { remap(next.reads.get_mut(name).ok_or("Unknown reading")?)?; }
        for index in &scope.actions { remap(&mut next.actions.get_mut(*index).ok_or("Unknown action")?.call)?; }
        scope.members = members;
        graph.parent = Some(graph::signature(draft)?);
        next.runtime = super::Runtime::Graph(Box::new(graph));
        next.validate()?;
        Ok(next)
    }
}

/// Build the same inspectable graph that can be assembled by hand. The rail
/// is an occurrence in the mounted document, never a placement to teleport.
pub fn carriage(
    subject:String, selection:String, axis:u8, target_m:f64, duration_ns:u64,
    threshold:f64, rearm_below:f64,
) -> Result<Draft,String> {
    use serde_json::json;
    if subject.trim().is_empty() || selection.trim().is_empty() || axis>2
        || !target_m.is_finite() || !(1_000_000..=60_000_000_000).contains(&duration_ns) {
        return Err("Select a rail, a finite target and a drive duration from 1 ms to 60 s".into());
    }
    let metre = json!({"nullable":{"number":{"min":-1e6,"max":1e6,"unit":"m"}}});
    let latch = json!({"nullable":"boolean"});
    let x = json!({"domain":metre,"meaning":"Rail position","unit":"m","delivery":"value"});
    let flag = json!({"domain":latch,"meaning":"Armed","delivery":"value"});
    let before = json!({"domain":{"object":{"previous":metre,"current":metre,"armed":latch}},
        "meaning":"Crossing history","delivery":"value"});
    let after = json!({"domain":{"object":{"previous":metre,"crossed":"boolean","armed":latch}},
        "meaning":"Crossing decision","delivery":"value"});
    let mut graph=Graph::direct();
    graph.retain=true;
    graph.nodes.insert("sample".into(),serde_json::from_value(json!({
        "version":1,
        "processor":{"kind":"compute","fields":{"history":{"record":{
            "current":{"read":"/event/current"},"previous":{"read":"/event/previous"},
            "armed":{"read":"/event/armed"}}}}},
        "inputs":{
            "current":{"source":{"from":"read","name":"rail","path":"/position_m"},"field":x},
            "previous":{"source":{"from":"previous","name":"previous"},"field":x},
            "armed":{"source":{"from":"previous","name":"armed"},"field":flag}
        },
        "outputs":{"history":before}
    })).map_err(|e|e.to_string())?);
    graph.nodes.insert("compare".into(),serde_json::from_value(json!({
        "version":1,
        "processor":{"kind":"convert","conversion":{"kind":"crossing","threshold":threshold,
            "rearm_below":rearm_below}},
        "inputs":{"sample":{"field":before,"source":{"from":"output","node":"sample","port":"history"}}},
        "outputs":{"decision":after}
    })).map_err(|e|e.to_string())?);
    graph.exports.insert("detector".into(),graph::Port { node:"compare".into(),port:"decision".into() });
    graph.state = serde_json::from_value(json!({"previous":{"domain":metre,"reset_on_resume":true},
        "armed":{"domain":latch}})).map_err(|e|e.to_string())?;
    graph.groups.push(Group { key:"return".into(), actions:vec![0],atomic:true,
        lifetime:Lifetime::Sequence{ duration_ms:duration_ns.div_ceil(1_000_000) as u32 }, retry_unapplied:false });
    graph.roles.insert("rail".into(),Role { owner:"desktop".into(),kind:"rail".into(),members:vec![subject.clone()],
        maximum:1,reads:vec!["rail".into()],actions:vec![0] });
    let draft:Draft=serde_json::from_value(json!({
        "name":"Return the carriage","budget_ms":5000,
        "reads":{"rail":{"owner":"desktop","member":"bench/position","version":1,"subject":subject,
            "args":{"selection":selection,"axis":axis}}},
        "runtime":{"graph":graph},"initial":{"previous":null,"armed":null},
        "memory":{"previous":{"read":"/model/detector/previous"},"armed":{"read":"/model/detector/armed"}},
        "result":{"read":"/model/detector/crossed"},
        "actions":[{"when":{"read":"/model/detector/crossed"},
            "call":{"owner":"desktop","member":"bench/target","subject":subject,"version":1,
                "args":{"selection":selection,"axis":axis,"position_m":target_m,"duration_ns":duration_ns}}}],
        "wake":{"period_ms":100,"limit":6000,"changes":["rail"]}
    })).map_err(|e|e.to_string())?;
    draft.validate()?;
    Ok(draft)
}


impl Draft {
    /// Assign every addressed read and action to a stable role. Preserve
    /// existing user choices on extension. Repeated calls for the same owner
    /// and subject follow that role when the installation is retargeted.
    pub fn assign_roles(&mut self) -> Result<(),String> {
        let super::Runtime::Graph(g)=&mut self.runtime else {
            return Err("Prepare a version 2 draft before assigning roles".into());
        };
        fn resolve<'a>(roles:&'a mut Fields<Role>, call:&Call) -> Result<&'a mut Role,String> {
            if call.subject.trim().is_empty() {
                return Err(format!("Choose a subject for {} before assigning roles",call.member));
            }
            let mut candidates=roles.iter().filter(|(_,role)|
                role.owner==call.owner && role.members.contains(&call.subject));
            let existing=candidates.next().map(|(name,_)|name.clone());
            if candidates.next().is_some() {
                return Err(format!("Choose which role should receive {}",call.member));
            }
            let name=match existing {
                Some(name)=>name,
                None=>(1..=256).map(|n|format!("role-{n}")).find(|name|!roles.contains_key(name))
                    .ok_or("Too many roles")?,
            };
            Ok(roles.entry(name).or_insert_with(||Role {
                owner:call.owner.clone(), kind:call.member.clone(), maximum:1,
                members:vec![call.subject.clone()], reads:vec![],actions:vec![],
            }))
        }
        for (name,c) in &self.reads {
            if !g.roles.values().any(|r| r.reads.contains(name)) {
                resolve(&mut g.roles,c)?.reads.push(name.clone());
            }
        }
        for (i,a) in self.actions.iter().enumerate() {
            if !g.roles.values().any(|r|r.actions.contains(&i)) {
                resolve(&mut g.roles,&a.call)?.actions.push(i);
            }
        }
        if g.roles.is_empty() { return Err("Choose readings or actions first".into()); }
        self.validate()
    }

    /// Keep the addressed operation and its acknowledgement-dependent state
    /// together. Crossing a transaction boundary needs an explicit regroup.
    pub fn swap_destinations(&mut self,a:usize,b:usize) -> Result<(),String> {
        if a>=self.actions.len() || b>=self.actions.len() {return Err("No adjacent action".into());}
        if let super::Runtime::Graph(g)=&mut self.runtime {
            if !g.groups.is_empty() && !g.groups.iter().any(|s|s.actions.contains(&a)&&s.actions.contains(&b)) {
                return Err("Move only within the same action group".into());
            }
            let swap=|i:&mut usize| {
                if *i==a { *i=b; } else if *i==b { *i=a; }
            };
            for role in g.roles.values_mut() {
                role.actions.iter_mut().for_each(swap);
                role.actions.sort_unstable();
            }
            for state in g.state.values_mut() {
                if let StateBoundary::Effect {action} = &mut state.boundary { swap(action); }
            }
        }
        self.actions.swap(a,b);
        self.validate()
    }
}
