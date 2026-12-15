//! Private, content-addressed mappings. A single weight artifact may serve
//! several jobs with different units or conventions. Never replace one
//! mapping with another just because their weight bytes are identical.
use super::*;
use lince_laboratory::geist::control::{Binding, Schema, forecast, project::Project};
use serde::{Deserialize, Serialize};
mod connect;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Mapping {
    job: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    forecast: Option<forecast::Interface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transfer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    encoder: Option<String>,
    schema: Schema,
    binding: Binding,
}
impl Mapping {
    pub(super) fn from_graph(schema:Schema,binding:Binding,revision:String) -> Self {
        Self { job:None, forecast:None, transfer:None, encoder:Some(revision), schema, binding }
    }
    pub(super) fn campaign(
        report: &lince_laboratory::geist::control::worker::campaign::Report,
    ) -> Result<Option<Self>, String> {
        let Some(package) = &report.package else { return Ok(None) };
        let d = &package.deployment;
        d.binding.validate(&d.schema)?;
        Ok(Some(Self {
            job: None,
            forecast:None,
            transfer: Some(digest(&("campaign", report.task, &report.frozen))?),
            encoder: None,
            schema: d.schema.clone(),
            binding: d.binding.clone(),
        }))
    }
    pub(super) fn transferred(
        report: &lince_laboratory::geist::control::project::transfer::Report,
    ) -> Result<Self, String> {
        let d = &report.package.deployment;
        d.binding.validate(&d.schema)?;
        Ok(Self {
            job: None,
            forecast:None,
            transfer: Some(digest(&(report.source, report.target, &report.options))?),
            encoder: None,
            schema: d.schema.clone(),
            binding: d.binding.clone(),
        })
    }
    pub(super) fn for_job(id: &str, project: &Project, queue:&Queue) -> Result<Self, String> {
        let schema = project.snapshot()?.schema;
        let binding = project.binding().clone();
        binding.validate(&schema)?;
        let forecast=queue.forecast_interface(id)?;
        if let Some(f)=&forecast && (f.generation!=schema.digest()? || !binding.actions.is_empty()) {
            return Err("A predictor must have the original generation and no write routes".into());
        }
        Ok(Self {
            job: Some(id.into()),
            forecast,
            transfer: None,
            encoder: project.sources.iter().find_map(|s|s.encoder.clone()),
            schema,
            binding,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Card {
    version: u32,
    artifact: String,
    family: String,
    shape: Option<(usize, usize)>,
    mapping: Option<Mapping>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Query {
    after: Option<String>,
    family: Option<String>,
    artifact: Option<String>,
    limit: Option<usize>,
    schema: Option<Schema>,
    binding: Option<Binding>,
    period_ns: Option<u64>,
    detail: bool,
    connect: bool,
    card: Option<String>,
}

pub(super) fn register(
    store: &Private,
    id: &str,
    model: &Model,
    mapping: Option<Mapping>,
) -> Result<(), String> {
    let shape = model.declared_shape().or_else(|| {
        mapping
            .as_ref()
            .map(|m| (m.binding.senses.len(), m.binding.outputs))
    });
    let card = Card {
        version: 1,
        artifact: id.into(),
        family: model.runtime_family().into(),
        shape,
        mapping,
    };
    archive::write(
        &store
            .0
            .join("policies")
            .join(id)
            .join(format!("{}.{}", card.family, digest(&card)?)),
        &card,
    )
}

impl Card {
    fn compatibility(&self, q: &Query) -> (&'static str, Vec<String>) {
        let mut differences = Vec::new();
        let Some(schema) = &q.schema else {
            return ("uncompared", differences);
        };
        let expected = q
            .binding
            .as_ref()
            .map(|b| (b.senses.len(), b.outputs))
            .or_else(||self.mapping.as_ref()?.forecast.as_ref().map(|f|
                (schema.inputs.len()+schema.outputs.len()+f.events.len()+usize::from(f.period_ns.is_none()),
                    schema.inputs.len())))
            .unwrap_or((schema.inputs.len(), schema.outputs.len()));
        if self.shape.is_some_and(|s| s != expected) {
            differences.push(format!(
                "Mapping needs {} inputs and {} outputs",
                expected.0, expected.1
            ));
        }
        let Some(mapping) = &self.mapping else {
            return (
                if !differences.is_empty() {
                    "incompatible"
                } else {
                    "needs-mapping"
                },
                differences,
            );
        };
        for (role, saved, offered) in [
            ("input", &mapping.schema.inputs, &schema.inputs),
            ("output", &mapping.schema.outputs, &schema.outputs),
        ] {
            if saved.len() != offered.len() {
                differences.push(format!("{role} channel count differs"));
            }
            for (index, (a, b)) in saved.iter().zip(offered).enumerate() {
                if a != b {
                    differences.push(format!("{role} {index} requires {} ({}, {:?}, {} to {}), offered {} ({}, {:?}, {} to {})",a.name,a.unit,a.kind,a.min,a.max,b.name,b.unit,b.kind,b.min,b.max));
                    if differences.len() >= 12 {
                        break;
                    }
                }
            }
        }
        if let Some(f)=&mapping.forecast {
            if schema.digest().ok()!=Some(f.generation) {
                differences.push("Predictor observations belong to a different owner generation".into());
            }
            if let (Some(expected),Some(actual))=(f.period_ns,q.period_ns) && expected!=actual {
                differences.push(format!("Requires a measured interval of {expected} ns"));
            }
            return (if differences.is_empty() {"prediction-only"}else{"incompatible"},differences);
        }
        if q.period_ns.is_some_and(|p| p != mapping.binding.period_ns) {
            differences.push(format!(
                "Requires a period of {} ns",
                mapping.binding.period_ns
            ));
        }
        if q.binding.as_ref().is_some_and(|b| b != &mapping.binding) {
            differences.push("Conversion, output routing, gate or timing differs".into());
        }
        let status = if !differences.is_empty() {
            "incompatible"
        } else if q.binding.is_none()
            && (q.period_ns.is_none()
                || Binding::direct(schema, mapping.binding.period_ns) != mapping.binding)
        {
            "needs-mapping"
        } else if mapping.schema.identity != schema.identity
            || mapping.schema.revision != schema.revision
        {
            "review-transfer"
        } else {
            "same-interface"
        };
        (status, differences)
    }
}

pub(super) fn page(store: &Private, q: Query) -> Result<Value, String> {
    if q.connect && q.artifact.is_none() {
        return Err("Select an artifact before requesting a reusable draft".into());
    }
    if let Some(schema) = &q.schema {
        schema.validate()?;
        if let Some(binding) = &q.binding {
            binding.validate(schema)?;
        }
    } else if q.binding.is_some() || q.period_ns.is_some() {
        return Err("Supply a feature schema for comparison".into());
    }
    if let Some(artifact) = &q.artifact {
        store.artifact(artifact)?;
    }
    let dir = store.0.join("policies");
    let limit = q.limit.unwrap_or(16).clamp(1, 64);
    // Page the native artifact list, including weights saved before policy
    // cards existed. Only read mappings on the requested page. The cursor
    // participates in comparisons only and never becomes a filesystem path.
    let mut keys = std::collections::BTreeSet::new();
    let mut select = |artifact: &str| -> Result<(), String> {
        let folder = dir.join(artifact);
        let mut add = |family: &str, hash: &str| {
            if q.family.as_deref().is_some_and(|name| name != family) {
                return;
            }
            let key = format!("{artifact}/{family}.{hash}");
            if q.card.as_ref().is_some_and(|name|name!=&key) {return;}
            if q.after.as_ref().is_some_and(|after| &key <= after) {
                return;
            }
            keys.insert(key);
            if keys.len() > limit + 1 {
                keys.pop_last();
            }
        };
        let mut indexed = false;
        if folder.try_exists().map_err(error)? {
            for entry in std::fs::read_dir(&folder).map_err(error)? {
                let entry = entry.map_err(error)?;
                let name = entry.file_name();
                let Some((family, hash)) = name.to_str().and_then(|s| s.split_once('.')) else {
                    continue;
                };
                if family.is_empty()
                    || !family.bytes().all(|b| b.is_ascii_lowercase())
                    || hash.len() != 64
                    || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                    || !entry.file_type().map_err(error)?.is_file()
                {
                    continue;
                }
                indexed = true;
                add(family, hash);
            }
        }
        if !indexed && store.model_envelope(artifact)? {
            add("unprofiled", "");
        }
        Ok(())
    };
    if let Some(artifact) = &q.artifact {
        if store.artifact(artifact)?.is_file() {
            select(artifact)?;
        }
    } else {
        let artifacts = store.0.join("artifacts");
        if artifacts.try_exists().map_err(error)? {
            for item in std::fs::read_dir(artifacts).map_err(error)? {
                let item = item.map_err(error)?;
                let file = item.file_name();
                if let Some(id) = file
                    .to_str()
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    && item.file_type().map_err(error)?.is_file()
                {
                    select(id)?;
                }
            }
        }
    }
    let mut items = Vec::new();
    let mut size = 0usize;
    let mut after = None;
    let mut more = keys.len() > limit;
    for key in keys.into_iter().take(limit) {
        let (artifact, rest) = key.split_once('/').ok_or("Invalid policy entry")?;
        let (family, hash) = rest.split_once('.').ok_or("Invalid policy family")?;
        let card: Card = if hash.is_empty() {
            Card {
                version: 1,
                artifact: artifact.into(),
                family: family.into(),
                shape: None,
                mapping: None,
            }
        } else {
            let card: Card = archive::load(&dir.join(&key))?.ok_or("Policy entry was withdrawn")?;
            if card.version != 1
                || card.family != family
                || card.artifact != artifact
                || digest(&card)? != hash
            {
                return Err("Damaged model library entry".into());
            }
            card
        };
        let (status, issues) = card.compatibility(&q);
        let mut row = json!({"card":key,"artifact":card.artifact,"family":card.family,"shape":card.shape,
            "job":card.mapping.as_ref().and_then(|m|m.job.as_deref()),
            "transfer":card.mapping.as_ref().and_then(|m|m.transfer.as_deref()),
            "period_ns":card.mapping.as_ref().map(|m|m.binding.period_ns),
            "identity":card.mapping.as_ref().map(|m|&m.schema.identity),
            "present":store.artifact(&card.artifact)?.is_file(),"compatibility":status,"differences":issues});
        if q.detail {
            row["mapping"] = json!(card.mapping);
        }
        if q.connect && row["present"]==true {
            match connect::draft(store, &card) {
                Ok(template)=>row["connection"]=template,
                Err(message)=>row["unavailable"]=json!(message),
            }
        }
        let bytes = serde_json::to_vec(&row).map_err(error)?.len();
        if size + bytes > 2 << 20 {
            if items.is_empty() {
                return Err("Request a summary without mapping details".into());
            }
            more = true;
            break;
        }
        size += bytes;
        items.push(row);
        after = Some(key);
    }
    Ok(
        json!({"version":1,"policies":items,"next":after.filter(|_|more),
        "providers":if q.after.is_none(){store.provider_library()?}else{vec![]},
        "review":"Check the mapping, permissions and target observations before activation. Unprofiled artifacts can be verified again."}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_laboratory::geist::control::Channel;
    #[test]
    fn compatibility_checks_units_timing_transfer_and_conversion_even_at_equal_width() {
        let schema = Schema {
            identity: "lift".into(),
            revision: 1,
            inputs: vec![Channel::real("height", "m", 0., 10.)],
            outputs: vec![Channel::real("force", "N", -5., 5.)],
        };
        let binding = Binding::direct(&schema, 1000);
        let card = Card {
            version: 1,
            artifact: "test".into(),
            family: "rule".into(),
            shape: Some((1, 1)),
            mapping: Some(Mapping {
                job: Some("job".into()),
                forecast: None,
                transfer: None,
                encoder: None,
                schema: schema.clone(),
                binding: binding.clone(),
            }),
        };
        let mut q = Query {
            schema: Some(schema),
            ..Default::default()
        };
        assert_eq!(card.compatibility(&q).0, "needs-mapping");
        q.period_ns = Some(1000);
        assert_eq!(card.compatibility(&q).0, "same-interface");
        q.period_ns = Some(1001);
        assert_eq!(card.compatibility(&q).0, "incompatible");
        q.period_ns = Some(1000);
        q.schema.as_mut().unwrap().identity = "lift-b".into();
        assert_eq!(card.compatibility(&q).0, "review-transfer");
        q.schema.as_mut().unwrap().inputs[0].unit = "ft".into();
        assert!(card.compatibility(&q).1[0].contains("ft"));
        q.schema.as_mut().unwrap().inputs[0].unit = "m".into();
        q.binding = Some(binding);
        q.binding.as_mut().unwrap().senses[0].offset = 1.;
        assert_eq!(card.compatibility(&q).0, "incompatible");
    }
}
