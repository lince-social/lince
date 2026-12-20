//! Bind a selected sample to the exact occurrence and face it acts on.
//! The caller chooses whether to hold this instantaneous value for the study.
use super::*;
use crate::driver::ailuros_project::studies::{Inputs, Pick, Point};

pub(super) fn on_face(p: &Point, b: &Built, face: &str) -> Result<(), String> {
    let (axis, side) = match face {
        "right" => (0, 1),
        "bottom" => (2, 0),
        "top" => (2, 1),
        _ => return Err("Select a supported boundary face for the sample".into()),
    };
    for i in 0..3 {
        let [lo, hi] = b.solid.extent_mm[i];
        let x = p.at_mm[i] - b.offset_mm[i];
        if x < lo - 1e-6 || x > hi + 1e-6 || (i == axis && (x - [lo, hi][side]).abs() > 1e-6) {
            return Err(format!(
                "{} at {:?} mm does not act on {face}",
                p.site, p.at_mm
            ));
        }
    }
    Ok(())
}

pub(super) fn read(
    s: &Session,
    b: &Built,
    r: &Recipe,
    inputs: &mut Inputs,
) -> Result<Vec<String>, String> {
    let mut report = Vec::new();
    for (role, pick) in [
        ("reaction", r.reaction.as_ref()),
        ("dissipation", r.loss.as_ref()),
    ] {
        let Some(pick) = pick else { continue };
        let p = pick.resolve(s, inputs)?;
        if r.occurrence.as_deref() != Some(p.occurrence.as_str()) {
            return Err(format!(
                "Choose the occurrence {} that receives {}",
                p.occurrence, p.site
            ));
        }
        if role == "reaction" {
            on_face(&p, b, "right")?;
            let [x, y, z] = p.force_n.ok_or("The sample carries no reaction")?;
            let moment = p.moment_nm.ok_or("This reaction has no reported moment")?;
            if y.abs() > 1e-9
                || z.abs() > 1e-9
                || moment.iter().any(|m| m.abs() > 1e-9)
                || (x != 0.
                    && [1, 2].iter().any(|&i| {
                        let [lo, hi] = b.solid.extent_mm[i];
                        (p.at_mm[i] - b.offset_mm[i] - 0.5 * (lo + hi)).abs() > 1e-6
                    }))
            {
                return Err("Eccentric force, shear or moment needs a spatial support study".into());
            }
            if r.force_n != Some(x) {
                return Err(format!(
                    "Review the linked reaction. Axial force must be {x} N"
                ));
            }
        } else {
            if r.heat != "insulated" {
                return Err("A held loss needs insulated heat mode".into());
            }
            on_face(&p, b, &r.source_face)?;
            let watts = p
                .loss_w
                .ok_or("No dissipated power is available at this site")?;
            if r.source_w != watts {
                return Err(format!(
                    "Review the linked loss. Applied power must be {watts} W"
                ));
            }
        }
        report.push(format!(
            "{} · {} at {:?} mm held constant and spread over the selected face",
            role,
            pick.text(),
            p.at_mm
        ));
    }
    Ok(report)
}

pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    force: NodeIdx,
    power: NodeIdx,
) -> [NodeIdx; 3] {
    caption(
        w,
        section,
        "Heat input · volume, bottom or top. Optional links use study kind, name, site and time in ns. Read the sample and pick its occurrence. The selected instant stays constant during the run.",
    );
    let row = look::wrap_row(w, section);
    let [face, reaction, loss] = [
        ("Heat input", "volume"),
        ("Reaction sample", ""),
        ("Loss sample", ""),
    ]
    .map(|(name, value)| {
        let col = look::column(w, row, 2.);
        caption(w, col, name);
        field(w, col, name, value, 170.)
    });
    for (label, source, target) in [
        ("Read reaction", reaction, force),
        ("Read loss", loss, power),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open a project first.");
            };
            let result = Pick::parse(&look::field_text(w, source))
                .and_then(|pick| pick.resolve(&shared.session.borrow(), &mut Inputs::default()));
            match result {
                Err(e) => v.say(w, e),
                Ok(point) => {
                    let value = if label == "Read reaction" {
                        point.force_n.map(|f| f[0])
                    } else {
                        point.loss_w
                    };
                    if let Some(n) = value {
                        w.set_field_text(target, &n.to_string());
                        v.say(w,format!("{} · {} ns · occurrence {} · local {:?} mm · force {:?} N · loss {:?} W", point.site,point.at_ns,point.occurrence,point.at_mm,point.force_n,point.loss_w));
                    } else {
                        v.say(w, "This sample has no such quantity.")
                    }
                }
            }
        });
    }
    [face, reaction, loss]
}

pub(super) fn set(r: &mut Recipe, [face, reaction, loss]: [String; 3]) -> Result<(), String> {
    let read = |v: String| (!v.trim().is_empty()).then(|| Pick::parse(&v)).transpose();
    r.source_face = face.trim().into();
    r.reaction = read(reaction)?;
    r.loss = read(loss)?;
    settings(r)?;
    Ok(())
}
