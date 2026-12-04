//! Draft bindings and their live readings are independent of publication.
use super::catalog::field;
use super::*;
use lince_content::{bus::MutationId, runs::RunState};
use serde_json::json;

pub const READINGS: &str = "spaces.shader.readings ";
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readings(pub [Option<String>; 8]);

pub fn current(w: &mut World, id: MutationId) -> Option<Readings> {
    let RunState::Running(p) = w.run_state(id)? else {
        return None;
    };
    p.partial?.get::<Readings>().cloned()
}

pub(super) struct BindingRun {
    pub(super) id: MutationId,
    cell: Option<Arc<str>>,
    organ: String,
    uid: String,
    effect: String,
    bindings: Value,
}

impl Castle {
    pub(super) fn draft_readings(&self, w: &mut World, draft: &Draft) -> Readings {
        let active = self.numeric.borrow();
        let run = active.as_ref().filter(|r| {
            r.cell.as_ref() == w.cell_source(self.item)
                && r.organ == draft.organ
                && r.uid == draft.uid
                && r.effect == draft.effect
                && r.bindings == draft.catalog["effects"][&draft.effect]["effect"]["bindings"]
        });
        run.and_then(|r| current(w, r.id)).unwrap_or_default()
    }

    pub(super) fn binding_controls(self: &Rc<Self>, w: &mut World, page: NodeIdx, d: &Draft) {
        let value = &d.catalog["effects"][&d.effect]["effect"]["bindings"];
        let bindings = value.as_array().map(Vec::as_slice).unwrap_or_default();
        let record = self.live.borrow().as_ref().and_then(|l| l.0);
        let job = if bindings.is_empty() {
            None
        } else {
            let mut request = value.clone();
            if !d.organ.is_empty()
                && let Some(list) = request.as_array_mut()
            {
                for binding in list {
                    let s = &mut binding["source"];
                    if s["record"].is_null() {
                        s["record"] = d.uid.clone().into();
                    }
                    if s["organ"].is_null() {
                        s["organ"] = d.organ.clone().into();
                    }
                }
            }
            let id = w.run(Some(self.item), record, &format!("{READINGS}{request}"));
            let c = self.clone();
            w.on_cleanup(move |w| {
                let mut active = c.numeric.borrow_mut();
                if active.as_ref().is_some_and(|r| r.id == id) {
                    active.take();
                }
                w.forget_run(id);
            });
            Some(id)
        };
        self.numeric.replace(job.map(|id| BindingRun {
            id,
            cell: w.cell_source(self.item).cloned(),
            organ: d.organ.clone(),
            uid: d.uid.clone(),
            effect: d.effect.clone(),
            bindings: value.clone(),
        }));
        let present = crate::parts::row(w, page);
        look::label(w, present, look::BODY, look::INK, "Numeric inputs");
        if let Some(id) = job {
            let c = self.clone();
            let mut mounted = false;
            w.effect(move |w| {
                let _ = w.run_state(id);
                if mounted && c.previewing.get() {
                    w.untrack(|w| c.preview(w));
                }
                mounted = true;
            });
        }
        for binding in bindings {
            let Some(slot) = binding["slot"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .filter(|s| *s < 8)
            else {
                continue;
            };
            self.binding_row(w, page, slot, binding, job);
        }
        if let Some(slot) =
            (0..8).find(|&slot| !bindings.iter().any(|b| b["slot"].as_u64() == Some(slot)))
        {
            self.binding_row(w, page, slot as usize, &Value::Null, None);
        }
    }

    fn binding_row(
        self: &Rc<Self>,
        w: &mut World,
        page: NodeIdx,
        slot: usize,
        binding: &Value,
        job: Option<MutationId>,
    ) {
        let title = if binding.is_null() {
            format!("Add input {slot}")
        } else {
            format!("Input {slot}")
        };
        look::label(w, page, look::SMALL, look::MUTED, &title);
        if let Some(id) = job {
            look::status(w, page, &title, move |w| {
                current(w, id)
                    .and_then(|v| v.0[slot].clone())
                    .unwrap_or_else(|| "Unavailable".into())
                    .into()
            });
        }
        let row = crate::parts::row(w, page);
        let name = field(
            w,
            row,
            "Input label",
            binding["label"].as_str().unwrap_or(""),
            64,
        );
        let source = &binding["source"];
        let organ = field(
            w,
            row,
            "Organ UID (blank for this Cell)",
            source["organ"].as_str().unwrap_or(""),
            256,
        );
        let record = field(
            w,
            row,
            "Record UID (blank for this Record)",
            source["record"].as_str().unwrap_or(""),
            256,
        );
        let row = crate::parts::row(w, page);
        let ns = field(
            w,
            row,
            "Extension namespace (blank for quantity)",
            source["field"]["namespace"].as_str().unwrap_or(""),
            128,
        );
        let parts = source["field"]["path"]
            .as_array()
            .map(|p| {
                p.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let path = field(
            w,
            row,
            "Field path (JSON array of keys)",
            &if parts.is_empty() {
                String::new()
            } else {
                source["field"]["path"].to_string()
            },
            2048,
        );
        let c = self.clone();
        crate::parts::castle_button(w, row, "Set input", move |w| {
            let text = |n| w.field_text(n).unwrap_or("").trim().to_owned();
            let (name, organ, record, ns, path) =
                (text(name), text(organ), text(record), text(ns), text(path));
            c.edit(w, |d| {
                if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {return Err("Use a readable input label".into());}
                let field = if ns.is_empty() && path.is_empty() {json!({"kind":"quantity"})} else {
                    let path: Vec<String> = serde_json::from_str(&path).map_err(|_| "Enter a JSON array of field names")?;
                    if ns.is_empty() || path.is_empty() || path.iter().any(String::is_empty) {return Err("Choose a namespace and field path".into());}
                    json!({"kind":"extension","namespace":ns,"path":path})
                };
                let source = json!({"organ":(!organ.is_empty()).then_some(organ),"record":(!record.is_empty()).then_some(record),"field":field});
                let b = &mut d.catalog["effects"][&d.effect]["effect"]["bindings"];
                if b.is_null() { *b = json!([]); }
                let b = b.as_array_mut().ok_or("The bindings must be an array")?;
                b.retain(|v| v["slot"].as_u64() != Some(slot as u64));
                b.push(json!({"slot":slot,"label":name,"source":source}));
                b.sort_by_key(|v| v["slot"].as_u64());
                d.dirty = true;
                Ok(())
            });
        });
        if !binding.is_null() {
            let c = self.clone();
            crate::parts::castle_button(w, row, "Remove binding", move |w| {
                c.edit(w, |d| {
                    let effect = &mut d.catalog["effects"][&d.effect]["effect"];
                    if effect["rules"].as_array().is_some_and(|r| {
                        r.iter().any(|v| v["binding"].as_u64() == Some(slot as u64))
                    }) {
                        return Err("Remove the rules that use this binding first".into());
                    }
                    effect["bindings"]
                        .as_array_mut()
                        .ok_or("No bindings")?
                        .retain(|v| v["slot"].as_u64() != Some(slot as u64));
                    d.dirty = true;
                    Ok(())
                })
            });
        }
    }
}
