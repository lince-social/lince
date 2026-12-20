//! Occurrence choices on the current bench. Editing a study never silently
//! selects it. Selecting a different study starts from its own initial state.
use super::super::inputs::{self, Binding, Override, Profile};
use super::*;
use crate::driver::ailuros_project::{
    self as project, Castle,
    studies::records::{self, fields, string, values},
};
use lince_ailuros_project::session::Edit;

fn typed(text: &str, unit: &str) -> Result<f64, String> {
    if unit == "1" {
        return inputs::quantity(text, unit);
    }
    let q = lince_ailuros_project::bench::parse_quantity(text).map_err(|e| e.to_string())?;
    let expected = inputs::symbol(unit).ok_or("Unknown parameter unit.")?;
    if q.unit != expected || !q.value.is_finite() {
        return Err(format!("Expected a finite value in {expected}"));
    }
    Ok(q.value)
}

pub(super) fn nominal(
    b: &Binding,
    text: &str,
    unit: &str,
) -> Result<(f64, String, &'static str), String> {
    let q = typed(text, unit)?;
    let suffix = inputs::symbol(unit).ok_or("Unknown parameter unit.")?;
    for (name, p) in &b.definition.parameters {
        if p.field.as_deref() == Some("Value") && (p.unit != unit || !(p.min..=p.max).contains(&q))
        {
            return Err(format!(
                "Check the Value binding for {name} · {} to {} {}",
                p.min, p.max, p.unit
            ));
        }
    }
    let written = value_field(text, q, unit, suffix)?;
    Ok((q, written, if suffix.is_empty() { "1" } else { suffix }))
}

/// Use the same engineering notation as a native sheet edit when both
/// readers recover the exact typed quantity. Other model units keep their
/// explicit suffix, including study inputs that have no KiCad shorthand.
fn value_field(text: &str, q: f64, unit: &str, suffix: &str) -> Result<String, String> {
    if matches!(unit, "ohm" | "farad" | "henry")
        && let Ok((value, written)) = super::super::selected::sheet_value(text, suffix)
        && value == q && inputs::quantity(&written, unit) == Ok(q)
    {
        return Ok(written);
    }
    let written = format!("{q} {suffix}").trim().to_owned();
    if inputs::quantity(&written, unit)? != q {
        return Err("The nominal value would change on the sheet.".into());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linked_resistor_and_a_native_symbol_write_one_readable_value() {
        let quantity = typed("2 kΩ", "ohm").unwrap();
        let field = value_field("2 kΩ", quantity, "ohm", "Ω").unwrap();
        assert_eq!(field, "2k");
        assert_eq!(inputs::quantity(&field, "ohm").unwrap(), 2000.);
        assert_eq!(super::super::super::circuit::value(&field), Some(2000.));
        assert!(typed("2 kV", "ohm").is_err());
        assert_eq!(value_field("5 V", 5., "volt", "V").unwrap(), "5 V");
    }
}

fn edit(
    bench: &Bench,
    s: &Shared,
    [study, part, name, text, source]: [String; 5],
    mode: u8,
) -> Result<(String, Edit), String> {
    let mut profile = Profile::load(&s.session.borrow(), &study, true)?;
    let at = if part.is_empty() {
        let selection = s
            .selected()
            .ok_or("Select a terminal or name the placed part.")?;
        if !matches!(
            selection.key,
            ObjectKey::SheetPin { .. } | ObjectKey::Contact { .. }
        ) {
            return Err("Choose a pin or a bench contact of the part.".into());
        }
        let live = bench.live.borrow();
        let live = live.as_ref().map_err(Clone::clone)?;
        let t = live.terminal(&s.session.borrow(), Some(&selection))?;
        live.binding_at(&t).unwrap_or((t.path, t.symbol))
    } else {
        let live = bench.live.borrow();
        let live = live.as_ref().map_err(Clone::clone)?;
        let targets: Vec<_> = live
            .bindings()
            .iter()
            .filter(|(_, b)| b.key.occurrence == part)
            .collect();
        let [(address, _)] = targets.as_slice() else {
            return Err(format!("Choose one model occurrence for {part}."));
        };
        (*address).clone()
    };
    let count = profile.settings.len();
    profile.settings.retain(|o| o.at != at || o.name != name);
    if mode == 2 {
        if count == profile.settings.len() {
            return Err(format!("No saved {name} override here."));
        }
    } else {
        let live = bench.live.borrow();
        let b = live
            .as_ref()
            .map_err(Clone::clone)?
            .bindings()
            .get(&at)
            .ok_or("Select a linked model occurrence.")?;
        let p = b
            .definition
            .parameters
            .get(&name)
            .ok_or_else(|| format!("{} has no parameter {name}", b.definition.id))?;
        let value = typed(&text, &p.unit)?;
        if !(p.min..=p.max).contains(&value) {
            return Err(format!("{name} admits {}–{} {}", p.min, p.max, p.unit));
        }
        if mode == 1 && source.is_empty() {
            return Err("Name the measured unit or run before saving a measured override.".into());
        }
        profile.settings.push(Override {
            at,
            digest: b.digest.clone(),
            name,
            unit: p.unit.clone(),
            value,
            measured: (mode == 1).then_some(source),
        });
    }
    let edit = Edit::Source {
        path: Profile::path(&study)?,
        bytes: profile.bytes()?,
    };
    Ok((study, edit))
}

pub(super) fn controls(w: &mut World, parent: NodeIdx, castle: &Rc<Castle>, bench: &Rc<Bench>) {
    let b = bench.clone();
    records::section(w, parent, castle, "Behavior inputs", move |w, p, v| {
        let form = fields(
            w,
            p,
            [
                ("Input study", "loading", 120.),
                ("Override part", "", 100.),
                ("Override parameter", "track", 125.),
                ("Override value", "10 kΩ", 110.),
                ("Measurement source", "", 185.),
            ],
        );
        let row = look::wrap_row(w, p);
        for (label, mode) in [
            ("Save occurrence override", 0),
            ("Save measured override", 1),
            ("Remove override", 2),
        ] {
            let v = v.clone();
            let b = b.clone();
            look::button(w, row, label, move |w| {
                let Some(shared) = v.shared(w) else { return };
                match edit(&b, &shared, values(w, form), mode) {
                    Ok((study, edit)) => project::apply_edit(
                        w,
                        &v,
                        &shared,
                        &format!("Behavior inputs for {study}"),
                        edit,
                    ),
                    Err(why) => v.say(w, why),
                }
            });
        }
        let row = look::wrap_row(w, p);
        for (title, enable) in [
            ("Enable study overrides", true),
            ("Use component values", false),
        ] {
            let v = v.clone();
            let b = b.clone();
            look::button(w, row, title, move |w| {
                let Some(s) = v.shared(w) else { return };
                let study = if enable {
                    string(w, form[0])
                } else {
                    String::new()
                };
                if enable {
                    let ready = Profile::load(&s.session.borrow(), &study, false).and_then(|p| {
                        let live = b.live.borrow();
                        p.confirm(live.as_ref().map_err(Clone::clone)?.bindings())
                    });
                    if let Err(e) = ready {
                        return v.say(w, e);
                    }
                }
                if w.get(b.input_study).as_ref() != study {
                    b.fresh.set(true);
                    w.set(b.input_study, Arc::from(study.as_str()));
                }
                v.say(
                    w,
                    if enable {
                        format!("Enabled occurrence overrides for {study}.")
                    } else {
                        "Using component values and declared defaults.".to_owned()
                    },
                );
            });
        }
        let current = b.clone();
        let view = v.clone();
        look::status(w, p, "Saved behavior inputs", move |w| {
            let Some(s) = view.shared(w) else {
                return "Open a project.".into();
            };
            let _ = w.get(s.turn);
            let study = string(w, form[0]);
            let profile = Profile::load(&s.session.borrow(), &study, false);
            let enabled = w.get(current.input_study);
            let state = if enabled.is_empty() {
                "component values".to_owned()
            } else {
                format!("enabled study {enabled}")
            };
            match profile {
                Ok(profile) => {
                    let entries = profile
                        .settings
                        .iter()
                        .map(|o| {
                            format!(
                                "{} / {} · {} = {} {} · {}",
                                o.at.0,
                                o.at.1,
                                o.name,
                                o.value,
                                o.unit,
                                o.measured.as_deref().unwrap_or("study override")
                            )
                        })
                        .collect::<Vec<_>>();
                    format!("Active · {state}\n{study} · {}", entries.join("\n")).into()
                }
                Err(e) => format!("Active · {state} · {e}").into(),
            }
        });
        let current = b.clone();
        look::status(w, p, "Effective model inputs", move |w| {
            let _ = w.get(current.controlled);
            let _ = w.get(current.solves);
            let _ = w.get(current.said);
            let _ = w.get(current.journal);
            let run = current.run.borrow();
            let held = run.timed();
            let live = current.live.borrow();
            match &*live {
                Err(e) => e.clone().into(),
                Ok(live) if !run.current(live) => "Paused. Transfer state or reset before reading timed inputs.".into(),
                Ok(live) => live
                    .bindings()
                    .values()
                    .map(|b| b.line(&held).unwrap_or_else(|e| e))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into(),
            }
        });
        let row = look::wrap_row(w, p);
        let current = b.clone();
        let pick = b.clone();
        look::keyed(
            w,
            row,
            move |w| {
                let _ = w.get(current.solves);
                current
                    .run
                    .borrow()
                    .controls()
                    .iter()
                    .filter(|c| c.turn.is_some())
                    .map(|c| c.name.clone())
                    .collect()
            },
            move |w, p, key| {
                let (key, b) = (key.clone(), pick.clone());
                look::button(w, p, &format!("Control {key}"), move |w| {
                    let text = b.select_input(w, key.clone());
                    w.set(b.said, Arc::from(text))
                })
            },
        );
    });
}
