//! One live Record per Shader Castle. The effect is published as a revisioned
//! extension through the existing validator and Record action.
use super::super::{
    computed,
    runs::{Run, RunCtx, Work},
};
use crate::bus::Reply;
use lince_spaces::shader::{LOOKUP, PUBLISH};
use nucleus::shader_effect::{Effect, Extension, NAMESPACE};
use serde_json::{Value as Json, json};
use std::sync::Arc;

pub(crate) mod readings;

struct Lookup(String);

/// The lookup of `spec`: a slug or UID, or `#<Record id>` (the Record an Area found, whose UID
/// `uid_of` gives; the UID is not a field the Castle can read).
pub fn query(
    spec: &str,
    uid_of: impl FnOnce(u64) -> Option<String>,
) -> Option<Arc<dyn computed::Query>> {
    let token = spec.strip_prefix(LOOKUP)?;
    let token = match token.strip_prefix('#').and_then(|id| id.parse().ok()) {
        Some(id) => uid_of(id).unwrap_or_default(),
        None => token.to_owned(),
    };
    Some(Arc::new(Lookup(token)))
}

impl computed::Query for Lookup {
    fn concerns(&self, event: &computed::Event<'_>, rows: Option<&[Json]>) -> bool {
        use transport::SyncEvent;
        let computed::Event::Sync(event) = event else {
            return false;
        };
        let uid = rows.and_then(|r| r.first()).and_then(|r| r["uid"].as_str());
        let relevant = |f: &nucleus::fact::Fact| {
            if uid == Some(&f.record_uid) || self.0 == f.record_uid {
                return true;
            }
            f.payload
                .as_deref()
                .and_then(|p| serde_json::from_str::<Json>(p).ok())
                .is_some_and(|p| p["slug"].as_str() == Some(&self.0))
        };
        match event {
            SyncEvent::Refresh => true,
            SyncEvent::Fact(f) => relevant(f),
            SyncEvent::Facts(fs) => fs.iter().any(relevant),
            _ => false,
        }
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> computed::Rows<'a> {
        Box::pin(async move {
            if self.0.is_empty() || self.0.chars().count() > 256 {
                return Ok(Vec::new());
            }
            let pool = &engine.store.pool;
            let Some(uid) = store::records::resolve_uid(pool, &self.0)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Ok(vec![]);
            };
            let Some(head) = store::records::head(pool, &uid)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Ok(vec![]);
            };
            let ext = store::records::get_extension(pool, &uid, NAMESPACE)
                .await
                .map_err(|e| e.to_string())?;
            let qty =
                super::super::effects::quantities(engine, std::iter::once(uid.as_str())).await?;
            Ok(vec![
                json!({"uid": uid, "head": head, "quantity": qty.get(&uid), "extension": ext.map(|e| e.to_string()), "shader_uid": uid}),
            ])
        })
    }
}

pub fn preset(energy: bool) -> Json {
    let source = if energy {
        nucleus::shader_effect::ENERGY
    } else {
        nucleus::shader_effect::CALM
    };
    let effect = Effect {
        version: 1,
        mode: Default::default(),
        programs: [("surface".into(), source.into())].into(),
        rules: vec![],
        fallback: "surface".into(),
        inputs: Default::default(),
        bindings: vec![],
    };
    json!(Extension::single(0, effect))
}

/// The draft preview uses the same quantity rules as the material on the Record.
#[cfg(test)]
pub fn selected(catalog: &Json, effect: &str, quantity: &str) -> Result<String, String> {
    selected_with_readings(catalog, effect, quantity, &Default::default())
}

pub fn selected_with_readings(
    catalog: &Json,
    effect: &str,
    quantity: &str,
    readings: &lince_spaces::shader::Readings,
) -> Result<String, String> {
    let ext: Extension = serde_json::from_value(catalog.clone()).map_err(|e| e.to_string())?;
    let effect = ext.selected(Some(effect)).ok_or("Select an effect")?;
    let value = if quantity.is_empty() {
        None
    } else {
        Some(
            nucleus::shader_effect::quantity_text(quantity)
                .ok_or("Use a decimal preview quantity")?,
        )
    };
    Ok(effect
        .selected_with_inputs(value, &numeric_values(effect, readings)?)
        .to_owned())
}

pub(crate) fn numeric_values(
    effect: &Effect,
    readings: &lince_spaces::shader::Readings,
) -> Result<nucleus::shader_effect::bindings::NumericValues, String> {
    nucleus::shader_effect::bindings::NumericValues::resolve(&effect.bindings, |source| {
        let binding = effect.bindings.iter().find(|b| &b.source == source)?;
        readings.0.get(usize::from(binding.slot))?.clone()
    })
}

/// Use the same program and preview quantity as the material on the Record.
pub fn embedded(
    catalog: &Json,
    id: &str,
    source: &str,
    quantity: &str,
    size: [u32; 2],
    readings: &lince_spaces::shader::Readings,
    frozen: bool,
) -> Result<lince_spaces::shader::Embedded, String> {
    use nucleus::shader_effect::spatial::Mode;
    let ext: Extension = serde_json::from_value(catalog.clone()).map_err(|e| e.to_string())?;
    let effect = ext.selected(Some(id)).ok_or("Select an effect.")?;
    let inputs = crate::effects::Inputs::new(
        size.map(|v| v as f32),
        nucleus::shader_effect::gpu_quantity(Some(quantity)),
    )
    .with_numeric(&numeric_values(effect, readings)?);
    let inputs = crate::effects::Inputs {
        mapped: effect.inputs.resolve(Some(quantity)),
        still: frozen,
        ..inputs
    };
    let (program, steps) = match &effect.mode {
        Mode::Mesh(settings) => {
            use crate::effects::mesh;
            if !mesh::shown() {
                return Err("Mesh previews are unavailable in this session.".into());
            }
            let signature = serde_json::to_string(&(
                settings,
                inputs.quantity,
                inputs.numeric,
                inputs.numeric_present,
                inputs.mapped.task as u32,
                inputs.mapped.progress,
                inputs.still,
            ))
            .map_err(|e| e.to_string())?;
            let plan = mesh::Plan::of_effect(settings, &std::sync::Arc::from(source), inputs);
            return Ok(lince_spaces::shader::Embedded::Mesh {
                revision: lince_wire::source_revision(&signature),
                mount: std::rc::Rc::new(move |w, _, parent| {
                    mesh::preview(w, parent, plan.clone(), size);
                }),
            });
        }
        _ if !lince_content::effect_preview::available() => {
            return Err("Embedded shader preview is unavailable in this session.".into());
        }
        Mode::Surface => (crate::effects::program(source, inputs), 0),
        Mode::Volume(_) if !crate::effects::volume::shown() => {
            return Err("Volume previews are unavailable in this session.".into());
        }
        Mode::Volume(v) => (
            crate::effects::volume::program(source, inputs, v.density),
            v.quality.steps(),
        ),
    };
    Ok(lince_spaces::shader::Embedded::Stage(
        lince_content::effect_preview::Adapted {
            program: program.into(),
            steps,
            frozen: false,
        },
    ))
}

pub fn preview(
    w: &mut lince_content::world::World,
    owner: lince_wire::ItemId,
    target: lince_spaces::shader::Target<'_>,
    catalog: &Json,
    effect: &str,
    source: &str,
    quantity: &str,
    readings: &lince_spaces::shader::Readings,
) -> Result<bool, String> {
    use nucleus::shader_effect::spatial::Mode;
    let ext: Extension = serde_json::from_value(catalog.clone()).map_err(|e| e.to_string())?;
    let draft = ext.selected(Some(effect)).ok_or("Select an effect")?;
    let mode = draft.mode.clone();
    let fx = w
        .ext::<crate::effects::Installed>()
        .ok_or("The effect preview is unavailable")?;
    if matches!(mode, Mode::Volume(_)) && !crate::effects::volume::shown() {
        fx.castle_preview(w, owner, None);
        return Err("Volume previews are unavailable in this session".into());
    }
    let inputs = crate::effects::Inputs::new(
        [0.0; 2],
        nucleus::shader_effect::gpu_quantity(Some(quantity)),
    )
    .with_numeric(&numeric_values(draft, readings)?);
    let inputs = crate::effects::Inputs {
        mapped: draft.inputs.resolve(Some(quantity)),
        ..inputs
    };
    use lince_spaces::shader::Target;
    Ok(match target {
        Target::Local(record) => {
            fx.castle_preview(w, owner, Some((record, source.into(), inputs, mode)))
        }
        Target::Organ(organ, uid) => {
            fx.remote_castle_preview(w, owner, organ, uid, source.into(), inputs, mode)
        }
    })
}

struct Publish {
    uid: String,
    catalog: Extension,
}

pub fn run(
    spec: &str,
    record: Option<&str>,
    _: &dyn Fn(u64) -> Option<String>,
) -> Option<Result<Box<dyn Run>, String>> {
    let body = spec.strip_prefix(PUBLISH)?;
    Some((|| {
        let uid = record.ok_or("Choose a Record first")?.to_owned();
        if body.len() > 196_608 {
            return Err("The complete effect catalog is limited to 192 KiB".to_owned());
        }
        let catalog: Extension = serde_json::from_str(body).map_err(|e| e.to_string())?;
        if !catalog.bounded() {
            return Err("The effect catalog exceeds the supported limits".into());
        }
        Ok(Box::new(Publish { uid, catalog }) as Box<dyn Run>)
    })())
}

impl Run for Publish {
    fn start(self: Box<Self>, engine: Arc<engine::Engine>, _: RunCtx) -> Work {
        Box::pin(async move {
            let revision = self.catalog.revision;
            engine
                .act(
                    engine::actions::Action::SetExtension {
                        target: self.uid,
                        namespace: NAMESPACE.into(),
                        fds: json!(self.catalog),
                    },
                    None,
                )
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            Ok(Some(Reply::new(revision)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn example_is_an_editable_surface_extension() {
        let catalog = preset(true);
        assert_eq!(selected(&catalog, "main", "-12.5").unwrap(), "surface");
        assert_eq!(
            catalog["effects"]["main"]["effect"]["programs"]["surface"],
            nucleus::shader_effect::ENERGY
        );
        assert!(catalog.get("body").is_none());
    }
}

pub(crate) fn install_authoring(w: &mut lince_content::world::World) {
    use lince_spaces::shader::rules::{Authoring, Preset};
    use nucleus::shader_effect as model;
    if w.ext::<Authoring>().is_some() {
        return;
    }
    w.set_ext(std::rc::Rc::new(Authoring {
        preset: |p| match p {
            Preset::Energy => model::ENERGY,
            Preset::Calm => model::CALM,
            Preset::Gradient => model::GRADIENT,
            Preset::Ripple => model::RIPPLE,
            Preset::Grain => model::GRAIN,
            Preset::Numeric => model::NUMERIC,
            Preset::Reward => model::REWARD,
            Preset::Reminder => model::REMINDER,
            Preset::Cleaning => model::CLEANING,
            Preset::Mesh => model::spatial::MESH_SHADE,
            Preset::Volume => model::spatial::VOLUME_CLOUD,
        },
        mapping: |raw, quantity| {
            let mapping = if raw.is_null() {
                model::InputMappings::default()
            } else {
                serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?
            };
            mapping.validate()?;
            Ok(mapping.resolve(quantity).label())
        },
        threshold: |value| {
            value.len() <= 128 && nucleus::DecimalValue::parse_inferred(value).is_ok()
        },
    }));
}
