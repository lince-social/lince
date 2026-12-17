//! Keep each explicit repair tied to one adapter, source and comparison.
use super::*;
use lince_content::{reactive::Signal, rows::NodeIdx};
use lince_laboratory::bracket::kernels::{Comparison, DRIVERS, Repair};
use std::collections::BTreeMap;

// The worker may have finished before the user clicked Cancel. The reply
// still has to pass this check on the Content thread before publication.
pub(super) fn publish(
    token: &lince_worker::Cancel,
    report: Result<String, String>,
    install: impl FnOnce(),
) -> Result<String, String> {
    if token.is_cancelled() {
        return Err("CAD study cancelled".into());
    }
    let text = report?;
    install();
    Ok(text)
}

#[derive(Default)]
struct Run {
    evidence: Option<Arc<Comparison>>,
    selected: Option<&'static str>,
    repairs: BTreeMap<&'static str, Repair>,
}

#[derive(Clone)]
pub(super) struct Study {
    run: Rc<RefCell<Run>>,
    message: Signal<Arc<str>>,
}

impl Study {
    pub(super) fn install(&self, w: &mut World, comparison: Comparison) {
        *self.run.borrow_mut() = Run {
            evidence: Some(Arc::new(comparison)),
            ..Run::default()
        };
        if w.peek(self.message).is_some() {
            w.set(
                self.message,
                "New comparison · review a driver's face history before choosing a rim.".into(),
            );
        }
    }
}

pub(super) fn controls(w: &mut World, body: NodeIdx) -> Study {
    let run = Rc::new(RefCell::new(Run::default()));
    let message = w.signal(Arc::<str>::from("No comparison yet."));
    let row = look::wrap_row(w, body);
    for (_, slug) in DRIVERS {
        let run = run.clone();
        look::button(w, row, &format!("Review {slug}"), move |w| {
            let mut r = run.borrow_mut();
            r.selected = None;
            let Some(record) = r.evidence.as_ref().and_then(|c| c.records.get(slug)) else {
                w.set(message, format!("{slug} · no usable evidence").into());
                return;
            };
            let mut text = record.history_description();
            if let Some(done) = r.repairs.get(slug) {
                text += &format!(" · repaired to {}", done.rim);
            }
            r.selected = Some(slug);
            w.set(message, text.into());
        });
    }
    let repair = run.clone();
    look::button(w, row, "Accept proposed rim", move |w| {
        let mut r = repair.borrow_mut();
        let Some(slug) = r.selected else {
            w.set(message, "Review a driver's face history first.".into());
            return;
        };
        let Some(record) = r.evidence.as_ref().and_then(|c| c.records.get(slug)) else {
            return;
        };
        match record.choose_rim() {
            Ok(choice) => {
                r.repairs.insert(slug, choice);
                w.set(
                    message,
                    format!(
                        "{slug} · bore {} · top repaired to rim {}",
                        choice.bore, choice.rim
                    )
                    .into(),
                );
            }
            Err(e) => w.set(message, e.into()),
        }
    });
    look::status(w, body, "Face references", move |w| w.get(message));
    let row = look::wrap_row(w, body);
    let field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(230.)),
        "New comparison JSON path",
        "",
        1024,
    );
    let exports = run.clone();
    let output = w.signal(Arc::<str>::from(
        "Export includes driver versions, STEP digest, operation maps and explicit repairs.",
    ));
    let busy = Rc::new(Cell::new(false));
    look::button(w, row, "Save comparison", move |w| {
        if busy.get() {
            return;
        }
        let snapshot = exports.borrow();
        let Some(evidence) = snapshot.evidence.clone() else {
            w.set(output, "Run a comparison before exporting.".into());
            return;
        };
        let filename = look::field_text(w, field);
        if filename.trim().is_empty() {
            w.set(output, "Specify a new output path.".into());
            return;
        }
        let path = crate::place_form::path(&filename);
        let repairs = snapshot.repairs.clone();
        let busy = busy.clone();
        busy.set(true);
        w.set(output, "Saving comparison snapshot…".into());
        crate::study_waiter::wait(
            w,
            move || -> Result<String, String> {
                #[derive(serde::Serialize)]
                struct Report<'a> {
                    comparison: &'a Comparison,
                    repairs: BTreeMap<&'static str, Repair>,
                }
                let dir = path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(std::path::Path::new("."));
                let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
                serde_json::to_writer(
                    &mut file,
                    &Report {
                        comparison: &evidence,
                        repairs,
                    },
                )
                .map_err(|e| e.to_string())?;
                file.as_file().sync_all().map_err(|e| e.to_string())?;
                file.persist_noclobber(&path).map_err(|e| e.to_string())?;
                Ok(format!("Saved comparison to {}", path.display()))
            },
            move |w, answer| {
                busy.set(false);
                if w.peek(output).is_some() {
                    w.set(output, answer.unwrap_or_else(|e| e).into());
                }
            },
        );
    });
    look::status(w, body, "Export", move |w| w.get(output));
    Study { run, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_worker::Cancel;

    #[test]
    fn a_late_cancel_preserves_explicit_repairs_until_a_new_comparison_lands() {
        let (mut content, _block) = lince_content::harness::headless_content(
            lince_stage::text::font::ui_font_db().unwrap(),
        )
        .unwrap();
        let w = &mut content.w;
        let comparison = |name: &str| Comparison {
            lines: vec![name.into()],
            records: BTreeMap::new(),
            qualifications: BTreeMap::new(),
        };
        let study = Study {
            message: w.signal(Arc::<str>::from("reviewed")),
            run: Rc::new(RefCell::new(Run {
                evidence: Some(Arc::new(comparison("first"))),
                selected: Some("occt"),
                repairs: BTreeMap::from([("occt", Repair { bore: 12, rim: 22 })]),
            })),
        };
        let cancelled = Cancel::new().unwrap();
        let completed = comparison("superseded");
        cancelled.cancel();
        assert!(
            publish(&cancelled, Ok("done".into()), || study
                .install(w, completed))
            .is_err()
        );
        let next = Cancel::new().unwrap();
        assert!(
            publish(&next, Err("worker failed".into()), || panic!(
                "published failure"
            ))
            .is_err()
        );
        {
            let run = study.run.borrow();
            assert_eq!(run.evidence.as_ref().unwrap().lines[0], "first");
            assert_eq!(run.selected, Some("occt"));
            assert_eq!(run.repairs["occt"].rim, 22);
        }
        publish(&next, Ok("done".into()), || {
            study.install(w, comparison("second"))
        })
        .unwrap();
        let run = study.run.borrow();
        assert_eq!(run.evidence.as_ref().unwrap().lines[0], "second");
        assert!(run.selected.is_none());
        assert!(run.repairs.is_empty());
    }
}
