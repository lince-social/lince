//! A Record's ordered rules choose one of its programs. Draft actions update the same
//! catalog held by the code editor. Applying an extension remains a separate user action.
use super::{Castle, Draft, MAX_CATALOG, catalog::field};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Calm,
    Energy,
    Gradient,
    Ripple,
    Grain,
    Numeric,
    Reward,
    Reminder,
    Cleaning,
    Mesh,
    Volume,
}

pub struct Authoring {
    pub preset: fn(Preset) -> &'static str,
    pub mapping: fn(&Value, Option<&str>) -> Result<String, String>,
    pub threshold: fn(&str) -> bool,
}

fn update(
    d: &mut Draft,
    edit: impl FnOnce(&mut Value, &mut String) -> Result<(), String>,
) -> Result<(), String> {
    let mut catalog = d.catalog.clone();
    let mut selected = d.program.clone();
    let effect = &mut catalog["effects"][&d.effect]["effect"];
    edit(effect, &mut selected)?;
    let programs = effect["programs"].as_object().ok_or("Missing programs")?;
    if programs.is_empty() || programs.len() > 8 || !programs.contains_key(&selected) {
        return Err("Choose one to eight programs and select an existing one".into());
    }
    let bytes = programs
        .values()
        .filter_map(Value::as_str)
        .map(str::len)
        .sum::<usize>();
    if bytes > 131072 || catalog.to_string().len() > MAX_CATALOG {
        return Err("The edited program bundle exceeds its size limit".into());
    }
    d.catalog = catalog;
    d.program = selected;
    d.dirty = true;
    Ok(())
}

impl Castle {
    pub(super) fn rule_controls(
        self: &Rc<Self>,
        w: &mut World,
        page: NodeIdx,
        d: &Draft,
        quantity: &str,
    ) {
        let Some(host) = w.ext::<Authoring>() else {
            return;
        };
        let e = &d.catalog["effects"][&d.effect]["effect"];
        look::heading(w, page, "Task and progress");
        let inputs = &e["inputs"];
        let derive = host.mapping;
        if let Ok(summary) = derive(inputs, d.quantity.as_deref().or(Some(quantity))) {
            look::label(w, page, look::SMALL, look::MUTED, &summary);
        }
        for (key, label) in [("task", "Task state"), ("progress", "Progress")] {
            let row = crate::parts::row(w, page);
            let mapped = inputs[key].is_object();
            let start = field(
                w,
                row,
                &format!("{label} start"),
                inputs[key]["start"].as_str().unwrap_or("0"),
                128,
            );
            let end = field(
                w,
                row,
                &format!("{label} end"),
                inputs[key]["end"].as_str().unwrap_or("1"),
                128,
            );
            let c = self.clone();
            crate::parts::castle_button(w, row, &format!("Apply {label} range"), move |w| {
                let a = look::field_text(w, start);
                let b = look::field_text(w, end);
                c.edit(w, |d| {
                    update(d, |e, _| {
                        e["inputs"][key] = json!({"start":a.trim(),"end":b.trim()});
                        derive(&e["inputs"], None)?;
                        Ok(())
                    })
                });
            });
            if mapped {
                let c = self.clone();
                crate::parts::castle_button(w, row, &format!("Disable {label} range"), move |w| {
                    c.edit(w, |d| {
                        update(d, |e, _| {
                            e["inputs"][key] = Value::Null;
                            Ok(())
                        })
                    })
                });
            }
        }
        let load = host.preset;
        let mode = e["mode"]["kind"].as_str().unwrap_or("surface");
        look::heading(w, page, "Program presets");
        for presets in [
            &[
                (Preset::Calm, "Calm ball"),
                (Preset::Energy, "Energy ball"),
                (Preset::Gradient, "Gradient"),
                (Preset::Ripple, "Ripple"),
                (Preset::Grain, "Grain"),
            ][..],
            &[
                (Preset::Numeric, "Numeric input glow"),
                (Preset::Reward, "Reward"),
                (Preset::Reminder, "Reminder"),
                (Preset::Cleaning, "Cleaning goo"),
            ][..],
        ] {
            if mode == "volume" {
                break;
            }
            let row = crate::parts::row(w, page);
            for &(preset, label) in presets {
                let c = self.clone();
                crate::parts::castle_button(w, row, label, move |w| {
                    c.edit(w, |d| {
                        update(d, |e, program| {
                            if matches!(
                                preset,
                                Preset::Reward | Preset::Reminder | Preset::Cleaning
                            ) {
                                e["programs"] = json!({"surface":load(preset)});
                                e["rules"] = json!([]);
                                e["fallback"] = "surface".into();
                                *program = "surface".into();
                            } else {
                                e["programs"][&*program] = load(preset).into();
                            }
                            Ok(())
                        })
                    })
                });
            }
        }
        let row = crate::parts::row(w, page);
        let c = self.clone();
        let default = match mode {
            "volume" => Preset::Volume,
            "mesh" => Preset::Mesh,
            _ => Preset::Calm,
        };
        crate::parts::castle_button(w, row, "Add program", move |w| {
            c.edit(w, |d| {
                update(d, |e, selected| {
                    let programs = e["programs"].as_object_mut().ok_or("Missing programs")?;
                    if programs.len() >= 8 {
                        return Err("An effect holds up to eight programs".into());
                    }
                    let key = (1..=9)
                        .map(|n| format!("program_{n}"))
                        .find(|k| !programs.contains_key(k))
                        .ok_or("No free program name")?;
                    programs.insert(key.clone(), load(default).into());
                    *selected = key;
                    Ok(())
                })
            })
        });
        if e["fallback"] != d.program {
            let c = self.clone();
            crate::parts::castle_button(w, row, "Use selected program as fallback", move |w| {
                c.edit(w, |d| {
                    update(d, |e, selected| {
                        e["fallback"] = json!(selected);
                        Ok(())
                    })
                })
            });
        }
        if e["programs"].as_object().is_some_and(|p| p.len() > 1) {
            let c = self.clone();
            crate::parts::castle_button(w, row, "Remove selected program", move |w| {
                c.edit(w, |d| {
                    update(d, |e, selected| {
                        if e["fallback"] == selected.as_str()
                            || e["rules"].as_array().is_some_and(|r| {
                                r.iter().any(|r| r["program"] == selected.as_str())
                            })
                        {
                            return Err(
                                "Choose another fallback and remove rules using this program first"
                                    .into(),
                            );
                        }
                        let next = e["fallback"].as_str().ok_or("Missing fallback")?.to_owned();
                        e["programs"]
                            .as_object_mut()
                            .ok_or("Missing programs")?
                            .remove(selected.as_str());
                        *selected = next;
                        Ok(())
                    })
                })
            });
        }
        look::heading(w, page, "Program selection rules");
        let rules = e["rules"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let mut sources: Vec<(Option<u64>, String)> = vec![(None, "Record quantity".into())];
        for b in e["bindings"].as_array().into_iter().flatten() {
            if let Some(slot) = b["slot"].as_u64() {
                sources.push((
                    Some(slot),
                    format!(
                        "{} · input {}",
                        b["label"].as_str().unwrap_or("Numeric"),
                        slot + 1
                    ),
                ));
            }
        }
        let programs: Vec<String> = e["programs"]
            .as_object()
            .into_iter()
            .flat_map(|p| p.keys().cloned())
            .collect();
        for (index, rule) in rules.iter().enumerate() {
            let col = look::column(w, page, 3.);
            let binding = rule["binding"].as_u64();
            let current = sources
                .iter()
                .find(|(id, _)| *id == binding)
                .map(|(_, name)| name.as_str())
                .unwrap_or("Missing numeric input");
            look::label(
                w,
                col,
                look::BODY,
                look::INK,
                &format!(
                    "{} · {} {} {} → {}",
                    index + 1,
                    current,
                    rule["operator"].as_str().unwrap_or(""),
                    rule["value"].as_str().unwrap_or(""),
                    rule["program"].as_str().unwrap_or("")
                ),
            );
            let row = crate::parts::row(w, col);
            let c = self.clone();
            let threshold = host.threshold;
            let input = field(
                w,
                row,
                "Exact decimal threshold",
                rule["value"].as_str().unwrap_or(""),
                128,
            );
            let original = rule.clone();
            crate::parts::castle_button(w, row, "Set threshold", move |w| {
                let value = look::field_text(w, input);
                let value = value.trim();
                if !threshold(value) {
                    w.set(c.status, "Enter a decimal threshold".into());
                    return;
                }
                c.set_rule(w, index, &original, "value", value.into());
            });
            for &(op, label) in &[
                ("less", "<"),
                ("at_most", "≤"),
                ("equal", "="),
                ("at_least", "≥"),
                ("greater", ">"),
            ] {
                let c = self.clone();
                let orig = rule.clone();
                crate::parts::castle_button(w, row, label, move |w| {
                    c.set_rule(w, index, &orig, "operator", op.into())
                });
            }
            let row = crate::parts::row(w, col);
            for (slot, name) in &sources {
                let c = self.clone();
                let orig = rule.clone();
                let slot = *slot;
                crate::parts::castle_button(w, row, name, move |w| {
                    c.set_rule(w, index, &orig, "binding", json!(slot))
                });
            }
            let row = crate::parts::row(w, col);
            for program in &programs {
                let c = self.clone();
                let orig = rule.clone();
                let p = program.clone();
                crate::parts::castle_button(w, row, &format!("Use {p}"), move |w| {
                    c.set_rule(w, index, &orig, "program", json!(p))
                });
            }
            for (label, offset) in [("Earlier", -1isize), ("Later", 1), ("Remove rule", 0)] {
                let orig = rule.clone();
                let c = self.clone();
                crate::parts::castle_button(w, col, label, move |w| {
                    c.edit(w, |d| {
                        update(d, |e, _| {
                            let rules = e["rules"].as_array_mut().ok_or("Missing rules")?;
                            if rules.get(index) != Some(&orig) {
                                return Err("This rule changed; select it again".into());
                            }
                            if offset == 0 {
                                rules.remove(index);
                            } else if let Some(next) = index
                                .checked_add_signed(offset)
                                .filter(|&i| i < rules.len())
                            {
                                rules.swap(index, next);
                            }
                            Ok(())
                        })
                    })
                });
            }
        }
        if rules.len() < 16 {
            let c = self.clone();
            crate::parts::castle_button(w, page, "Add quantity rule", move |w| {
                c.edit(w,|d|update(d,|e,selected|{
            let rules=e["rules"].as_array_mut().ok_or("Missing rules")?;
            if rules.len()>=16 {return Err("An effect accepts up to sixteen rules".into());}
            rules.push(json!({"binding":null,"operator":"less","value":"0","program":selected}));Ok(())
        }))
            });
        }
    }

    fn set_rule(&self, w: &mut World, index: usize, original: &Value, key: &str, value: Value) {
        self.edit(w, |d| {
            update(d, |e, _| {
                let rule = e["rules"]
                    .get_mut(index)
                    .filter(|r| *r == original)
                    .ok_or("This rule changed; select it again")?;
                rule[key] = value;
                Ok(())
            })
        });
    }
}
