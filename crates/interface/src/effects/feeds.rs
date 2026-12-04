use super::*;
use crate::adapter::spaces::shader::readings::{REFERENCE, Reference};
use lince_content::bus::MutationId;
use lince_spaces::shader::{READINGS, Readings, current_readings};
use nucleus::shader_effect::Effect;
use std::collections::HashSet;

/// One reference and one set of numeric bindings per visible placement. The
/// latest requested spec owns its reply, including the first unavailable value.
#[derive(Default)]
pub(super) struct Feeds {
    distant: HashSet<ItemId>,
    visible: HashSet<ItemId>,
    active: HashMap<(ItemId, bool), (String, Option<RecordId>, MutationId)>,
    used: HashSet<(ItemId, bool)>,
}
impl Feeds {
    pub(super) fn at_distance(&mut self, item: ItemId, pixels: f32, threshold: f32) -> bool {
        self.visible.insert(item);
        let distant = pixels
            < threshold
                * if self.distant.contains(&item) {
                    1.15
                } else {
                    0.85
                };
        if distant {
            self.distant.insert(item);
        } else {
            self.distant.remove(&item);
        }
        distant
    }
    fn request(
        &mut self,
        w: &mut World,
        item: ItemId,
        numeric: bool,
        record: Option<RecordId>,
        spec: String,
    ) -> MutationId {
        let key = (item, numeric);
        self.used.insert(key);
        if let Some((old, r, id)) = self.active.get(&key)
            && *old == spec
            && *r == record
        {
            return *id;
        }
        if let Some((_, _, id)) = self.active.remove(&key) {
            w.forget_run(id);
        }
        let id = w.run(Some(item), record, &spec);
        self.active.insert(key, (spec, record, id));
        id
    }
    pub(super) fn reference(
        &mut self,
        w: &mut World,
        item: ItemId,
        organ: &str,
        uid: &str,
    ) -> Option<Reference> {
        let args = serde_json::to_string(&(organ, uid)).ok()?;
        let id = self.request(w, item, false, None, format!("{REFERENCE}{args}"));
        w.run_state(id)?
            .progress()?
            .partial
            .as_ref()?
            .get::<Option<Reference>>()?
            .clone()
    }
    pub(super) fn readings(
        &mut self,
        w: &mut World,
        item: ItemId,
        record: Option<RecordId>,
        reference: Option<(&str, &str)>,
        effect: &Effect,
    ) -> Readings {
        if effect.bindings.is_empty() {
            return Readings::default();
        }
        let mut bindings = effect.bindings.clone();
        if let Some((organ, uid)) = reference {
            for b in &mut bindings {
                if b.source.record.is_none() {
                    b.source.record = Some(uid.to_owned());
                }
                if !organ.is_empty() && b.source.organ.is_none() {
                    b.source.organ = Some(organ.to_owned());
                }
            }
        }
        let Ok(body) = serde_json::to_string(&bindings) else {
            return Readings::default();
        };
        let id = self.request(w, item, true, record, format!("{READINGS}{body}"));
        current_readings(w, id).unwrap_or_default()
    }
    pub(super) fn finish(&mut self, w: &mut World) {
        self.active.retain(|key, (_, _, id)| {
            if self.used.contains(key) {
                true
            } else {
                w.forget_run(*id);
                false
            }
        });
        self.used.clear();
        self.distant.retain(|i| self.visible.contains(i));
        self.visible.clear();
    }
}
