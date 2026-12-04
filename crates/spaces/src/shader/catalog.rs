//! Structured catalog controls edit the same draft as the source editor.
use super::*;
use serde_json::json;

pub(super) fn field(w: &mut World, row: NodeIdx, name: &str, text: &str, limit: usize) -> NodeIdx {
    look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        name,
        text,
        limit,
    )
}
fn label(raw: &str) -> Result<String, String> {
    let text = raw.trim();
    if text.is_empty() || text.len() > 64 || text.chars().any(char::is_control) {
        return Err("Use 1–64 bytes of readable label text".into());
    }
    Ok(text.into())
}
impl Castle {
    pub(super) fn catalog_controls(self: &Rc<Self>, w: &mut World, page: NodeIdx, draft: &Draft) {
        let named = &draft.catalog["effects"][&draft.effect];
        let default = draft.catalog["default_effect"].as_str().unwrap_or("");
        look::label(
            w,
            page,
            look::BODY,
            look::INK,
            &format!("Effect {} · default {default}", draft.effect),
        );
        let row = crate::parts::row(w, page);
        let name = field(
            w,
            row,
            "Effect label",
            named["label"].as_str().unwrap_or(""),
            64,
        );
        let c = self.clone();
        crate::parts::castle_button(w, row, "Rename", move |w| {
            let text = w.field_text(name).unwrap_or("").to_owned();
            c.edit(w, |d| {
                d.catalog["effects"][&d.effect]["label"] = label(&text)?.into();
                d.dirty = true;
                Ok(())
            });
        });
        if draft.effect != default {
            let c = self.clone();
            crate::parts::castle_button(w, row, "Make default", move |w| {
                c.edit(w, |d| {
                    d.catalog["default_effect"] = d.effect.clone().into();
                    d.dirty = true;
                    Ok(())
                })
            });
        }
        let count = draft.catalog["effects"].as_object().map_or(0, |e| e.len());
        if count > 1 {
            let c = self.clone();
            crate::parts::castle_button(w, row, "Remove selected effect", move |w| {
                c.edit(w, |d| {
                    let effects = d.catalog["effects"].as_object().ok_or("Missing effects")?;
                    let default = d.catalog["default_effect"].as_str().unwrap_or("");
                    let next = if default != d.effect && effects.contains_key(default) {
                        default
                    } else {
                        effects
                            .keys()
                            .find(|key| **key != d.effect)
                            .ok_or("Keep one effect")?
                    };
                    let next = next.to_owned();
                    let program = effects[&next]["effect"]["fallback"]
                        .as_str()
                        .ok_or("Missing fallback")?
                        .to_owned();
                    d.catalog["effects"]
                        .as_object_mut()
                        .ok_or("Missing effects")?
                        .remove(&d.effect);
                    d.catalog["default_effect"] = next.clone().into();
                    d.effect = next;
                    d.program = program;
                    d.dirty = true;
                    Ok(())
                })
            });
        }
        if count < 8 {
            let row = crate::parts::row(w, page);
            let id = field(w, row, "New effect ID", "", 64);
            let name = field(w, row, "New effect label", "", 64);
            let c = self.clone();
            crate::parts::castle_button(w, row, "Create from selected", move |w| {
                let id = w.field_text(id).unwrap_or("").trim().to_owned();
                let name = w.field_text(name).unwrap_or("").to_owned();
                c.edit(w, |d| {
                    let effects = d.catalog["effects"].as_object().ok_or("Missing catalog")?;
                    if effects.len() >= 8
                        || effects.contains_key(&id)
                        || id.is_empty()
                        || id.len() > 64
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    {
                        return Err("Choose a new effect ID using letters, numbers, - or _".into());
                    }
                    let mut copy = effects.get(&d.effect).ok_or("Select an effect")?.clone();
                    copy["label"] = label(&name)?.into();
                    let mut catalog = d.catalog.clone();
                    catalog["effects"][&id] = copy;
                    if catalog.to_string().len() > MAX_CATALOG {
                        return Err("The catalog exceeds 192 KiB".into());
                    }
                    d.catalog = catalog;
                    d.effect = id;
                    d.dirty = true;
                    Ok(())
                });
            });
        }
        let mode = &named["effect"]["mode"];
        look::label(
            w,
            page,
            look::BODY,
            look::INK,
            &format!("Mode · {}", mode["kind"].as_str().unwrap_or("surface")),
        );
        let row = crate::parts::row(w, page);
        for (title, kind) in [
            ("Surface", "surface"),
            ("Sphere", "sphere"),
            ("Plane", "plane"),
            ("Cuboid", "cuboid"),
            ("Volume", "volume"),
        ] {
            let c = self.clone();
            crate::parts::castle_button(w, row, title, move |w| {
                c.edit(w, |d| {
                    let mode = &mut d.catalog["effects"][&d.effect]["effect"]["mode"];
                    match kind {
                        "surface" => *mode = json!({"kind":"surface"}),
                        "volume" if mode["kind"] == "volume" => (),
                        "volume" => {
                            *mode = json!({"kind":"volume","quality":"medium","density":4.0})
                        }
                        shape => {
                            if mode["kind"] != "mesh" {
                                *mode = json!({"kind":"mesh"});
                            }
                            mode["shape"] = shape.into();
                        }
                    }
                    d.dirty = true;
                    Ok(())
                })
            });
        }
        if mode["kind"] == "volume" {
            let row = crate::parts::row(w, page);
            let density = field(w, row, "Density", &mode["density"].to_string(), 16);
            for quality in ["low", "medium", "high"] {
                let c = self.clone();
                crate::parts::castle_button(w, row, quality, move |w| {
                    let density = w
                        .field_text(density)
                        .unwrap_or("")
                        .trim()
                        .parse::<f32>()
                        .ok();
                    c.edit(w, |d| {
                        let density = density
                            .filter(|n| n.is_finite() && *n > 0.0)
                            .ok_or("Use a positive finite density")?;
                        d.catalog["effects"][&d.effect]["effect"]["mode"] =
                            json!({"kind":"volume","density":density,"quality":quality});
                        d.dirty = true;
                        Ok(())
                    })
                });
            }
        }
    }
}
