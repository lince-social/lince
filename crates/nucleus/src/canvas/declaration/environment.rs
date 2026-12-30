use crate::canvas::View;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<Box<super::space::Space>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighting: Option<Lighting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_plane: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_depth: Option<f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub views: BTreeMap<String, SavedView>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lighting {
    pub ambient: [f32; 3],
    pub exposure: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SavedView {
    pub center: [f64; 2],
    pub zoom: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spatial: Option<View>,
}

impl Environment {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(space) = &self.space {
            space.validate()?;
        }
        if self.lighting.as_ref().is_some_and(|l| {
            !l.ambient.iter().all(|v| v.is_finite() && *v >= 0.) || !l.exposure.is_finite()
        }) || self.working_plane.is_some_and(|v| !v.is_finite())
            || self
                .selection_depth
                .is_some_and(|v| !v.is_finite() || v <= 0.)
            || self.views.len() > 64
            || self.views.iter().any(|(name, view)| {
                !crate::canvas::style::valid_name(name)
                    || !view.center.iter().all(|n| n.is_finite())
                    || !view.zoom.is_finite()
                    || view.zoom <= 0.
                    || view.spatial.as_ref().is_some_and(|v| !v.validate())
            })
        {
            return Err("Invalid workspace lighting, working plane or named view.".into());
        }
        Ok(())
    }

    pub(super) fn merge(&self, live: &Self, file: &Self) -> Result<Option<Self>, String> {
        let mut next = live.clone();
        if super::changed(&self.space, &live.space, &file.space)? {
            next.space.clone_from(&file.space);
        }
        if super::changed(&self.lighting, &live.lighting, &file.lighting)? {
            next.lighting.clone_from(&file.lighting);
        }
        if super::changed(
            &self.working_plane,
            &live.working_plane,
            &file.working_plane,
        )? {
            next.working_plane = file.working_plane;
        }
        if super::changed(
            &self.selection_depth,
            &live.selection_depth,
            &file.selection_depth,
        )? {
            next.selection_depth = file.selection_depth;
        }
        for key in self.views.keys().chain(file.views.keys()) {
            if super::changed(
                &self.views.get(key),
                &live.views.get(key),
                &file.views.get(key),
            )? {
                match file.views.get(key) {
                    Some(view) => {
                        next.views.insert(key.clone(), view.clone());
                    }
                    None => {
                        next.views.remove(key);
                    }
                }
            }
        }
        Ok((&next != live).then_some(next))
    }
}
