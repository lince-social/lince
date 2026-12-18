//! The Part group's solids (Ailuros 04, "Build solids by extrusion, revolution, Boolean
//! operations, drilling, rounding, shelling and patterns. Support several bodies, named datums
//! and sections. Extend the sheet metal tools to relate a folded carrier and its flat drawing to
//! the same bends and stock.").
//!
//! **The route.** With a part open (`New part` or `Edit part`), type a `Solid command` and press
//! `Add solid feature`: `datum plane side at 0,0,0 tilt 90`, `extrude 3 20 as plate`,
//! `revolve 5 about e4 as boss`, `union plate boss as carrier`, `drill carrier/face:top 6 at 0,0`,
//! `round 4/edge:p2 2`, `shell 4/face:top 1.5`, `pattern 9/face:bore 4 15`, `section side`,
//! `sheet side thickness 2 width 40 length 60 k 0.44 as bracket`,
//! `flange bracket length 30 radius 3 angle 90`, `name 4 plate` ([`part_edit::SOLID_HELP`]).
//! Each is previewed like every other change of the part and saved only by `Accept change`, so
//! the feature list under `mechanical/` stays the design authority.
//!
//! **What is shown.** `Bodies` names every body the part holds after its last feature, by the
//! names a builder gave them, and every section. `Sheet metal` states, for each sheet, its stock,
//! the flat blank and its bend lines from [`lince_world::sheet_metal::Sheet::flat`] and the
//! folded section from [`lince_world::sheet_metal::Sheet::folded`]: both from the one statement
//! of stock, flanges and bends, so the folded carrier and its flat drawing share every bend.
//!
//! **Evaluation.** `Evaluate solids` sends the part's lowered program to the released kernel's
//! worker ([`lince_laboratory::bracket::solids::evaluate`]), confined and bounded, off the Content
//! thread; `Solid evaluation` shows each body's volume with the kernel's error bound, its area and
//! centroid, and each section's area, or why the kernel refused. `Cancel solid evaluation` stops
//! it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_laboratory::bracket::solids as evaluator;
use lince_worker::Cancel;
use lince_world::cad::edit::{self as part_edit, number};
use lince_world::cad::history::{self as cad, History, body_key};
use lince_world::cad::solid::Evaluation;

use super::super::{Castle, caption};
use super::{Editor, current, propose, status, value_line};

/// The evaluation this group runs, besides the part's own bytes.
struct Solids {
    result: Signal<Arc<str>>,
    running: RefCell<Option<Arc<Cancel>>>,
    /// The last answer, with the names its keys read as, for `Show body`.
    answer: RefCell<Option<(String, BTreeMap<String, String>, Evaluation)>>,
    /// `Body volume` and `Section area`: one body's measures from the last answer.
    body: Signal<Arc<str>>,
    section: Signal<Arc<str>>,
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let solids = Rc::new(Solids {
        result: w.signal(Arc::<str>::from("no solid evaluation run")),
        running: RefCell::default(),
        answer: RefCell::default(),
        body: w.signal(Arc::<str>::from("press Evaluate solids, then Show body")),
        section: w.signal(Arc::<str>::from("press Evaluate solids, then Show body")),
    });

    let row = look::wrap_row(w, section);
    caption(w, row, "Solid command");
    // A whole command, so longer than the other fields.
    let command = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(320.)),
        "Solid command",
        "",
        256,
    );
    {
        let (v, e) = (view.clone(), editor.clone());
        look::button(w, row, "Add solid feature", move |w| {
            let text = look::field_text(w, command);
            propose(w, &v, &e, move |history| {
                part_edit::parse_solid(history, &text).map_err(|e| e.to_string())
            });
        });
    }
    status(w, section, view, editor, "Solid commands", |_, _, _| {
        part_edit::SOLID_HELP.to_owned()
    });
    value_line(w, section, view, editor, "Bodies", |_, _, part| match part {
        None => "no part open".to_owned(),
        Some((path, history, _)) => bodies_text(&path, &history),
    });
    value_line(w, section, view, editor, "Sheet metal", |_, _, part| match part {
        None => "no part open".to_owned(),
        Some((_, history, _)) => sheets_text(&history),
    });

    let row = look::wrap_row(w, section);
    {
        let (v, e, s) = (view.clone(), editor.clone(), solids.clone());
        look::button(w, row, "Evaluate solids", move |w| evaluate(w, &v, &e, &s));
    }
    {
        let s = solids.clone();
        look::button(w, row, "Cancel solid evaluation", move |w| {
            let running = s.running.borrow().clone();
            match running {
                Some(cancel) => {
                    cancel.cancel();
                    w.set(s.result, Arc::from("cancelling the solid evaluation…"));
                }
                None => w.set(s.result, Arc::from("no solid evaluation is running")),
            }
        });
    }
    {
        let s = solids.clone();
        look::status(w, section, "Solid evaluation", move |w| w.get(s.result));
    }

    // One body of the last answer, its volume first, so it reads as a number; and its area in
    // one section.
    let row = look::wrap_row(w, section);
    caption(w, row, "Evaluated body");
    let body_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(120.)),
        "Evaluated body",
        "",
        64,
    );
    caption(w, row, "Evaluated section");
    let section_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(120.)),
        "Evaluated section",
        "",
        64,
    );
    {
        let s = solids.clone();
        look::button(w, row, "Show body", move |w| {
            let typed = [body_field, section_field].map(|f| look::field_text(w, f));
            let (body, cut) = match &*s.answer.borrow() {
                None => (
                    "no evaluation yet: press Evaluate solids".to_owned(),
                    "no evaluation yet: press Evaluate solids".to_owned(),
                ),
                Some((path, labels, e)) => shown_body(path, labels, e, &typed[0], &typed[1]),
            };
            w.set(s.body, Arc::from(body));
            w.set(s.section, Arc::from(cut));
        });
    }
    {
        let s = solids.clone();
        look::status(w, section, "Body volume", move |w| w.get(s.body));
    }
    {
        let s = solids.clone();
        look::status(w, section, "Section area", move |w| w.get(s.section));
    }
}

/// The key of the body or section a builder typed: its number, its name, or its label.
fn key_named(labels: &BTreeMap<String, String>, typed: &str) -> Option<String> {
    let typed = typed.trim();
    labels
        .iter()
        .find(|(key, label)| {
            key.as_str() == typed
                || label.as_str() == typed
                || label.strip_prefix(typed).is_some_and(|rest| rest.starts_with(" ("))
        })
        .map(|(key, _)| key.clone())
}

/// `Body volume` and `Section area` for the typed body and section of one answer.
fn shown_body(
    path: &str,
    labels: &BTreeMap<String, String>,
    e: &Evaluation,
    body: &str,
    section: &str,
) -> (String, String) {
    let name = |key: &str| labels.get(key).cloned().unwrap_or_else(|| key.to_owned());
    let Some(b) = key_named(labels, body).and_then(|k| e.body(&k).cloned()) else {
        let why = format!("{path} has no evaluated body {:?}", body.trim());
        return (why.clone(), why);
    };
    let volume = format!(
        "{} mm³ ± {} · {} of {path} · kernel {} {}",
        number(b.volume_mm3),
        number(b.volume_error_mm3),
        name(&b.body),
        e.kernel,
        e.version
    );
    let cut = if section.trim().is_empty() {
        "no section typed".to_owned()
    } else {
        match key_named(labels, section).and_then(|k| e.section(&k, &b.body).map(|a| (k, a))) {
            Some((k, area)) => format!(
                "{} mm² · section {} through {}",
                number(area),
                name(&k),
                name(&b.body)
            ),
            None => format!("{path} has no evaluated section {:?}", section.trim()),
        }
    };
    (volume, cut)
}

/// `Evaluate solids`: the open part rebuilt, its program sent to the released kernel off the
/// Content thread. Refusals land in `Solid evaluation`.
fn evaluate(w: &mut World, view: &Rc<Castle>, editor: &Rc<Editor>, solids: &Rc<Solids>) {
    let refuse = |w: &mut World, why: String| w.set(solids.result, Arc::from(why));
    let Some(shared) = view.shared(w) else {
        return refuse(w, "Refused: open or start a project first.".into());
    };
    let Some((path, history, _)) = current(&shared, editor) else {
        return refuse(w, "Refused: press New part first: there is no part to evaluate.".into());
    };
    if solids.running.borrow().is_some() {
        return refuse(
            w,
            "A solid evaluation is already running: wait for it or cancel it.".into(),
        );
    }
    let built = match cad::rebuild(&history) {
        Ok(built) => built,
        Err(failures) => {
            return refuse(
                w,
                format!("Refused for {path}: {}.", cad::describe(&failures)),
            );
        }
    };
    let cancel = match Cancel::new() {
        Ok(cancel) => Arc::new(cancel),
        Err(e) => return refuse(w, format!("Refused: no cancel handle ({e}).")),
    };
    *solids.running.borrow_mut() = Some(cancel.clone());
    let program = built.program.clone();
    let labels = labels(&history, &built);
    w.set(
        solids.result,
        Arc::from(format!(
            "evaluating {path} · {} steps, {} body(ies), {} section(s) under the worker limits…",
            program.steps.len(),
            built.bodies.len(),
            program.sections.len()
        )),
    );
    let s = solids.clone();
    crate::study_waiter::wait(
        w,
        move || {
            evaluator::evaluate(&program, &cancel)
                .map(|e| (evaluation_text(&labels, &e), labels, e))
        },
        move |w, outcome: Result<(String, BTreeMap<String, String>, Evaluation), String>| {
            s.running.borrow_mut().take();
            let text = match outcome {
                Ok((text, labels, e)) => {
                    *s.answer.borrow_mut() = Some((path.clone(), labels, e));
                    format!("{path} · {text}")
                }
                Err(why) => {
                    s.answer.borrow_mut().take();
                    format!("{path} · not evaluated: {why}")
                }
            };
            w.set(s.result, Arc::from(text));
        },
    );
}

/// Each body's and section's program key with the name a builder reads.
fn labels(history: &History, built: &cad::Built) -> BTreeMap<String, String> {
    built
        .bodies
        .iter()
        .chain(&built.sections)
        .map(|id| (body_key(*id), history.label(*id)))
        .collect()
}

/// A kernel's answer as a builder reads it.
fn evaluation_text(labels: &BTreeMap<String, String>, e: &Evaluation) -> String {
    let name = |key: &str| labels.get(key).cloned().unwrap_or_else(|| key.to_owned());
    let mut parts = vec![format!("kernel {} {}", e.kernel, e.version)];
    for b in &e.bodies {
        parts.push(format!(
            "{}: {} mm³ ± {} · area {} mm² · centroid ({}, {}, {}) mm",
            name(&b.body),
            number(b.volume_mm3),
            number(b.volume_error_mm3),
            number(b.area_mm2),
            number(b.centroid_mm[0]),
            number(b.centroid_mm[1]),
            number(b.centroid_mm[2])
        ));
    }
    for s in &e.sections {
        parts.push(format!(
            "section {} through {}: {} mm²",
            name(&s.section),
            name(&s.body),
            number(s.area_mm2)
        ));
    }
    parts.join(" | ")
}

/// The bodies the part holds after its last feature, by name, and its sections.
fn bodies_text(path: &str, history: &History) -> String {
    let built = match cad::evaluate(history) {
        Ok(built) => built,
        Err(failures) => return format!("{path} fails: {}", cad::describe(&failures)),
    };
    if built.bodies.is_empty() {
        return "no body yet".to_owned();
    }
    let kind = |id| {
        history
            .feature(id)
            .map_or("feature", |f| f.kind.word())
    };
    let bodies: Vec<String> = built
        .bodies
        .iter()
        .map(|id| format!("{} {}", history.label(*id), kind(*id)))
        .collect();
    let mut text = format!(
        "{} body(ies): {} · {} step(s) for the kernel",
        bodies.len(),
        bodies.join(" · "),
        built.program.steps.len()
    );
    if !built.sections.is_empty() {
        let sections: Vec<String> = built.sections.iter().map(|id| history.label(*id)).collect();
        text.push_str(&format!(" · sections {}", sections.join(", ")));
    }
    if built.solid.volume_mm3 > 0. {
        text.push_str(&format!(
            " · plain plate, closed form {} mm³",
            number(built.solid.volume_mm3)
        ));
    }
    text
}

/// Each sheet's stock, flat blank with its bend lines, and folded section, from the one
/// statement of its stock, flanges and bends.
fn sheets_text(history: &History) -> String {
    let Ok(built) = cad::evaluate(history) else {
        return "the part does not evaluate".to_owned();
    };
    if built.sheets.is_empty() {
        return "no sheet: type sheet PLANE thickness MM width MM length MM k K".to_owned();
    }
    built
        .sheets
        .iter()
        .map(|(id, sheet)| {
            let stock = sheet.stock;
            let head = format!(
                "{}: stock {} mm × {} mm wide, K {}",
                history.label(*id),
                number(stock.thickness),
                number(stock.width),
                number(stock.k)
            );
            let (flat, folded) = match (sheet.flat(), sheet.folded()) {
                (Ok(flat), Ok(folded)) => (flat, folded),
                (Err(why), _) | (_, Err(why)) => return format!("{head} · {why}"),
            };
            let bends: Vec<String> = flat
                .bends
                .iter()
                .map(|line| {
                    format!(
                        "{} mm (R {}, {}°)",
                        number(line.station),
                        number(line.bend.inside_radius),
                        number(line.bend.angle_deg)
                    )
                })
                .collect();
            let refold = match flat.refold() {
                Ok(f) if f
                    .tangent_lengths
                    .iter()
                    .zip(&sheet.flanges)
                    .all(|(a, b)| (a - b).abs() <= 1e-9)
                    && f.tangent_lengths.len() == sheet.flanges.len() =>
                {
                    "the blank refolds to the same flanges".to_owned()
                }
                Ok(_) => "the blank does not refold to these flanges".to_owned(),
                Err(why) => format!("the blank does not refold: {why}"),
            };
            format!(
                "{head} · flat blank {} × {} mm · bend lines at {} · folded section {} mm² · {refold}",
                number(flat.length),
                number(stock.width),
                if bends.is_empty() {
                    "none".to_owned()
                } else {
                    bends.join(", ")
                },
                number(folded.area())
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::cad::edit::Change;

    fn accept(history: &History, command: &str) -> History {
        let change = part_edit::parse_solid(history, command).expect(command);
        let preview = part_edit::preview(history, &change).expect(command);
        assert!(preview.acceptable(), "{command}: {preview}");
        preview.candidate
    }

    /// The Part group's solid route: a named upright datum, a sheet on it with one 90° flange,
    /// and its flat blank stated from the same stock and bend. By hand, for t = 2, R = 3, K = 0.5
    /// and flanges 60 and 30 mm: the blank is 60 + 30 + (3 + 1) × π/2 = 96.2832 mm long, its
    /// bend line at 60 + π = 63.1416 mm, and the folded section 2 × (90 + (3 + 1) × π/2) =
    /// 192.5664 mm².
    #[test]
    fn a_sheet_and_its_flat_blank_share_the_stock_and_the_bend() {
        let mut part = part_edit::new_part("bracket").expect("a new part");
        part = accept(&part, "datum plane side tilt 90");
        part = accept(&part, "sheet side thickness 2 width 40 length 60 k 0.5 as strip");
        part = accept(&part, "flange strip length 30 radius 3 angle 90");
        let text = sheets_text(&part);
        assert!(text.starts_with("strip ("), "{text}");
        assert!(text.contains("flat blank 96.2832 × 40 mm"), "{text}");
        assert!(text.contains("bend lines at 63.1416 mm (R 3, 90°)"), "{text}");
        assert!(text.contains("folded section 192.5664 mm²"), "{text}");
        assert!(text.contains("refolds to the same flanges"), "{text}");
        let bodies = bodies_text("mechanical/bracket.json", &part);
        assert!(bodies.starts_with("1 body(ies): strip ("), "{bodies}");
        // A flange is stated in full: no default angle stands in for the builder's.
        assert!(part_edit::parse_solid(&part, "flange strip length 30 radius 3").is_err());
        // Renaming keeps every reference.
        let sheet = part.named("strip").expect("named");
        let renamed = part_edit::propose(
            &part,
            &Change::Name {
                feature: sheet,
                name: "carrier".into(),
            },
        )
        .expect("a rename");
        assert!(sheets_text(&renamed).starts_with("carrier ("));
    }

    /// The kernel's answer is shown by the names a builder gave the bodies and sections.
    #[test]
    fn an_evaluation_reads_by_name() {
        use lince_world::cad::solid::{BodyMeasure, SCHEMA, SectionMeasure};
        let labels = BTreeMap::from([
            ("4".to_owned(), "plate (4)".to_owned()),
            ("9".to_owned(), "mid (9)".to_owned()),
        ]);
        let e = Evaluation {
            schema: SCHEMA.into(),
            kernel: "brepkit".into(),
            version: "4.12.9".into(),
            bodies: vec![BodyMeasure {
                body: "4".into(),
                volume_mm3: 25_600.,
                volume_error_mm3: 0.001,
                area_mm2: 8_320.,
                centroid_mm: [0., 0., 4.],
                extent_mm: [[-40., 40.], [-20., 20.], [0., 8.]],
            }],
            sections: vec![SectionMeasure {
                section: "9".into(),
                body: "4".into(),
                area_mm2: 3_200.,
            }],
        };
        let text = evaluation_text(&labels, &e);
        assert_eq!(
            text,
            "kernel brepkit 4.12.9 | plate (4): 25600 mm³ ± 0.001 · area 8320 mm² · centroid \
             (0, 0, 4) mm | section mid (9) through plate (4): 3200 mm²"
        );

        // `Show body` finds a body and a section by name, number or label, and says when the
        // answer has no such body.
        let path = "mechanical/plate.json";
        for (body, section) in [("plate", "mid"), ("4", "9"), ("plate (4)", "mid (9)")] {
            assert_eq!(
                shown_body(path, &labels, &e, body, section),
                (
                    "25600 mm³ ± 0.001 · plate (4) of mechanical/plate.json · kernel brepkit \
                     4.12.9"
                        .to_owned(),
                    "3200 mm² · section mid (9) through plate (4)".to_owned()
                )
            );
        }
        let (volume, cut) = shown_body(path, &labels, &e, "pin", "mid");
        assert_eq!(volume, "mechanical/plate.json has no evaluated body \"pin\"");
        assert_eq!(cut, volume);
        let (_, cut) = shown_body(path, &labels, &e, "plate", "far");
        assert_eq!(cut, "mechanical/plate.json has no evaluated section \"far\"");
        // A name is not a prefix: "pla" names nothing.
        assert!(shown_body(path, &labels, &e, "pla", "").0.contains("no evaluated body"));
    }
}
