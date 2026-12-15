//! Static contract of an extension. Subjects and grants remain at the owner.
use super::{Call, Catalogue, Domain, Fields, graph::Field, stream::Delivery};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Kind { Read, Event, Action }

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub member: String,
    pub kind: Kind,
    pub authority: String,
    pub recovery: String,
    pub reference: String,
    pub handler: String,
    pub positive_case: String,
    pub refusal_case: String,
    #[serde(default)]
    pub review: bool,
    #[serde(default)]
    pub inputs: Fields<Field>,
    pub output: Option<Field>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub owner: String,
    pub subject_kind: String,
    pub deployment: String,
    pub version: u32,
    pub members: Vec<Member>,
}

fn label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.contains(char::is_control)
}

impl Declaration {
    pub fn validate(&self) -> Result<(), String> {
        if !label(&self.owner) || self.owner.len() > 200
            || matches!(self.owner.as_str(), "native" | "engine" | "protein" | "geist"
                | "laboratory" | "desktop" | "design" | "services")
            || !label(&self.subject_kind) || !label(&self.deployment) || self.version == 0
            || self.members.is_empty() || self.members.len() > 512
            || crate::json::encoded_len(self).map_err(|e| e.to_string())? > 512 << 10
        {
            return Err("Invalid extension identity, version or declaration size".into());
        }
        let mut unique = BTreeSet::new();
        for entry in &self.members {
            if !unique.insert(&entry.member) || entry.inputs.len() > 128
                || ![&entry.member, &entry.authority, &entry.recovery, &entry.reference, &entry.handler,
                    &entry.positive_case, &entry.refusal_case].into_iter().all(|s| label(s))
                || entry.positive_case == entry.refusal_case
                || (entry.kind != Kind::Action && (entry.output.is_none() || entry.review))
            {
                return Err("Incomplete, duplicate or inconsistent extension operation".into());
            }
            for (name, field) in &entry.inputs {
                if !label(name) || name.contains(['/', '~']) {
                    return Err("Invalid extension argument name".into());
                }
                field.validate()?;
            }
            if let Some(field) = &entry.output {
                field.validate()?;
                if entry.kind == Kind::Event && (field.delivery != Delivery::Event
                    || !matches!(&field.domain, Domain::Object(_))) {
                    return Err("An extension event must declare its object payload and event delivery".into());
                }
            }
        }
        Ok(())
    }

    /// Compare the committed operation set and the live offer independently.
    /// A hidden member may be omitted for a restricted caller only.
    pub fn reconcile(&self, catalog: &Value, restricted: bool) -> Result<(), String> {
        if catalog["version"] != self.version || catalog.get("owner").is_some_and(|s| s != &self.owner) {
            return Err("Changed extension owner or version".into());
        }
        let actual = catalog["members"].as_array().ok_or("Missing extension members")?;
        if actual.len() > self.members.len() || !restricted && actual.len() != self.members.len() {
            return Err("Extension membership changed".into());
        }
        let mut seen = BTreeSet::new();
        for item in actual {
            let call = Catalogue::address(&self.owner, u64::from(self.version), item)
                .ok_or("Invalid extension address")?;
            let member = self.members.iter().find(|v| v.member == call.member)
                .ok_or("Undeclared extension operation")?;
            if call.version != self.version || !seen.insert(call.member)
                || item.get("contract").is_some_and(|v|
                    serde_json::from_value::<Member>(v.clone()).as_ref().ok() != Some(member))
            {
                return Err("Duplicate, stale or incompatible extension declaration".into());
            }
        }
        Ok(())
    }

    pub fn accepts(&self, call: &Call, write: bool) -> Result<&Member, String> {
        call.validate()?;
        let operation = self.members.iter().find(|v| v.member == call.member)
            .ok_or("Unknown extension operation")?;
        if call.owner != self.owner || call.version != self.version
            || (operation.kind == Kind::Action) != write || call.subject.is_empty()
            || !(call.args.is_null() && operation.inputs.is_empty()
                || call.args.as_object().is_some_and(|m| m.len() == operation.inputs.len()
                    && operation.inputs.iter().all(|(key, field)| {
                        m.get(key).is_some_and(|value| field.domain.accepts(value))
                    })))
        {
            return Err("Incompatible extension address, mode or fields".into());
        }
        Ok(operation)
    }
}

fn field_at<'a>(root:&'a super::Domain,path:&str)->Result<&'a super::Domain,String>{
    use super::Domain;
    let mut current=root;
    for segment in path.split('/').skip(1) {
        let key=segment.replace("~1","/").replace("~0","~");
        if let Domain::Nullable(inner)=current {current=inner;}
        current=match current {
            Domain::Object(map)|Domain::Variant(map)=>map.get(&key),
            Domain::List{max,element} if key.parse::<u32>().is_ok_and(|i|i<*max)=>Some(element.as_ref()),
            Domain::Tensor{shape,element} if key.parse::<usize>().is_ok_and(|n|
                super::graph::elements(shape).is_some_and(|len|n<len))=>Some(element.as_ref()),
            _=>None,
        }.ok_or_else(||format!("Unknown extension field {path}"))?;
    }
    Ok(current)
}

impl Declaration {
    /// Compare the typed routes with the installed contract, independently
    /// of the concrete value produced by a sample or a particular model.
    pub fn check_connections(&self, draft:&super::Draft)->Result<(),String>{
        use super::{Domain, Runtime,graph::{Source,direct_domain},stream::Delivery};
        let Runtime::Graph(g)=&draft.runtime else {return Ok(())};
        let trigger=g.trigger.as_ref();
        for (key,call) in draft.reads.iter().filter(|(_,c)|c.owner==self.owner) {
            let member=self.accepts(call,false)?;
            let output=member.output.as_ref().ok_or("Missing extension output")?;
            if let Some(t)=trigger.filter(|t|t.source==*key) {
                if member.kind!=Kind::Event || output.delivery!=Delivery::Event ||
                    !matches!(&output.domain,Domain::Object(shape) if shape==&t.fields) {
                    return Err(format!("{} does not offer the selected event fields",call.member));
                }
            }
            for (name,node) in &g.nodes {
                for (input,edge) in &node.inputs {
                    let path=match &edge.source {
                        Source::Read{name,path} if name==key && member.kind==Kind::Read=>path.as_str(),
                        Source::Event{path} if trigger.is_some_and(|t|t.source==*key)
                            && (path=="/payload" || path.starts_with("/payload/"))=>&path[8..],
                        _=>continue,
                    };
                    let from=field_at(&output.domain,path)?;
                    let unit=match from { Domain::Number{unit,..}=>Some(unit.as_str()),
                        _ if path.is_empty()=>output.unit.as_deref(),_=>None };
                    let compatible=direct_domain(from,&edge.field.domain,unit)
                        && (unit.is_none() || edge.field.unit.as_deref()==unit)
                        && (path.is_empty() && member.kind!=Kind::Event || output.frame.is_some())
                            .then_some(&output.frame).is_none_or(|f|f==&edge.field.frame)
                        && (output.delivery==edge.field.delivery ||
                            output.delivery==Delivery::Event && edge.field.delivery==Delivery::Value);
                    if !compatible {return Err(format!(
                        "{name}.{input} needs a conversion from {}{path} in {}",call.member,self.owner));}
                }
            }
        }
        for action in draft.actions.iter().filter(|a|a.call.owner==self.owner) {
            let member=self.accepts(&action.call,true)?;
            for (path,slot) in &action.slots {
                let mut parts=path.trim_start_matches('/').splitn(2,'/');
                let first=parts.next().ok_or("Missing extension argument")?;
                let expected=member.inputs.get(first).ok_or("Unknown extension argument")?;
                let leaf=if let Some(nested)=parts.next() {
                    field_at(&expected.domain,&format!("/{nested}"))?
                } else { &expected.domain };
                if !direct_domain(&slot.domain,leaf,expected.unit.as_deref()) {
                    return Err(format!("Incompatible slot {}{path}",action.call.member));
                }
                if let super::Expr::Read(p)=&slot.value
                    && let Some(result)=p.strip_prefix("/model/")
                    && let Some(port)=g.exports.get(result)
                    && let Some(field)=g.nodes.get(&port.node).and_then(|n|n.outputs.get(&port.port))
                    && (expected.frame!=field.frame || !first.contains('/') && first.len()+1==path.len()
                        && expected.unit!=field.unit) {
                    return Err(format!("Convert the unit or frame before writing {}{path}",action.call.member));
                }
            }
        }
        Ok(())
    }
}
