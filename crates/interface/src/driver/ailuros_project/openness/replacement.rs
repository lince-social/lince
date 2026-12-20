//! Qualify an independent divider model against declared voltage limits.
use super::super::studies::records;
use super::*;
use lince_ailuros_project::dependencies::replacement::{
    METHOD, OPERATION, PREFIX, Procedure, Trial,
};

#[derive(Clone, Copy)]
struct Form {
    id: NodeIdx,
    names: [NodeIdx; 5],
    values: [NodeIdx; 5],
    evidence: NodeIdx,
}
impl Form {
    fn model(self, w: &mut World) -> Result<Procedure, String> {
        let [revision, sheet, connector, high, low] = records::values(w, self.names);
        let number = |text: String| {
            text.parse::<f64>()
                .map_err(|_| "Enter the numeric value in the stated unit.".to_string())
        };
        let [v, r, a, b, t] = records::values(w, self.values).map(number);
        Ok(Procedure {
            service: records::string(w, self.id),
            revision,
            sheet,
            connector,
            high,
            low,
            volts: v?,
            meter_ohm: r?,
            expected_v: [a?, b?],
            tolerance_v: t?,
        })
    }
    fn read(self, w: &mut World, s: &Session) -> Result<(), String> {
        let m = Procedure::read(s, &records::string(w, self.id))?;
        for (node, text) in
            self.names
                .into_iter()
                .zip([&m.revision, &m.sheet, &m.connector, &m.high, &m.low])
        {
            w.set_field_text(node, text);
        }
        for (node, value) in self.values.into_iter().zip([
            m.volts,
            m.meter_ohm,
            m.expected_v[0],
            m.expected_v[1],
            m.tolerance_v,
        ]) {
            w.set_field_text(node, &value.to_string())
        }
        let path = s
            .review()
            .decision(&m.service)
            .and_then(|d| {
                d.evidence
                    .iter()
                    .filter_map(ObjectRef::path)
                    .find(|p| p.starts_with(PREFIX))
            })
            .unwrap_or("");
        w.set_field_text(self.evidence, path);
        Ok(())
    }
    fn current(self, w: &mut World, s: &Session) -> Result<Procedure, String> {
        let model = self.model(w)?;
        if model != Procedure::read(s, &model.service)? {
            return Err("Save the changed model before running or citing it.".into());
        }
        Ok(model)
    }
}
fn summary(result: &Trial) -> String {
    let [ideal, loaded] = result.observed_v;
    let reference = result.model.expected_v;
    format!(
        "{} · {} · revision {} · ideal {ideal:.6} V · loaded {loaded:.6} V · expected {:.6} and {:.6} V ± {:.6} V · no service access",
        if result.passed { "Passed" } else { "Failed" },
        result.model.service,
        result.model.revision,
        reference[0],
        reference[1],
        result.model.tolerance_v
    )
}

pub(super) fn controls(w: &mut World, section: NodeIdx, v: &Rc<Castle>, id: NodeIdx) {
    records::section(w, section, v, "Local replacement", move |w, body, v| {
        caption(
            w,
            body,
            &format!(
                "Declare a service affecting {OPERATION} with the alternative {METHOD}. Enter the original limits before substituting. Pins 1, 2 and 3 are supply, tap and return."
            ),
        );
        let names = records::fields(
            w,
            body,
            [
                ("Local model revision", "1", 75.),
                ("Replacement sheet", "electronics/divider.kicad_sch", 300.),
                ("Divider connector", "J1", 80.),
                ("Upper arm", "R1", 80.),
                ("Lower arm", "R2", 80.),
            ],
        );
        let values = records::fields(
            w,
            body,
            [
                ("Supply V", "5", 80.),
                ("Loaded meter Ω", "1000", 90.),
                ("Ideal target V", "2.5", 95.),
                ("Loaded target V", "1.666666667", 135.),
                ("Limit V", "0.001", 90.),
            ],
        );
        let [evidence] = records::fields(w, body, [("Replacement evidence", "", 410.)]);
        let form = Form {
            id,
            names,
            values,
            evidence,
        };
        let row = look::wrap_row(w, body);
        {
            let v = v.clone();
            look::button(w, row, "Load local model", move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open a project first.");
                };
                let result = form.read(w, &shared.session.borrow());
                v.say(
                    w,
                    result
                        .map(|_| "Local model loaded.".to_string())
                        .unwrap_or_else(|e| e),
                )
            });
        }
        for (cite, label) in [(false, "Save local model"), (true, "Cite replacement")] {
            let v = v.clone();
            look::button(w, row, label, move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open a project first.");
                };
                let edit = {
                    let s = shared.session.borrow();
                    if cite {
                        form.current(w, &s).and_then(|m| {
                            Trial::cite(&s, &m.service, &records::string(w, evidence))
                        })
                    } else {
                        form.model(w).and_then(|m| m.edit(&s))
                    }
                };
                match edit {
                    Ok(e) => apply_edit(w, &v, &shared, label, e),
                    Err(e) => v.say(w, e),
                }
            });
        }
        records::action(w, row, v, "Run replacement offline", move |w, s| {
            let service = form.current(w, s)?.service;
            let (path, trial) = Trial::execute(s, &service)?;
            w.set_field_text(evidence, &path);
            Ok(summary(&trial))
        });
        records::show(w, body, v, "Local model result", move |w, s| {
            let id = records::string(w, id);
            let verified = s.verified_review();
            let blocks = verified.adoptable(Phase::Custom).err().unwrap_or_default();
            let status = if let Some(b) = blocks.iter().find(|b| b.operation == OPERATION) {
                format!("Blocked · {} · {}", b.item, b.reason)
            } else if verified.decision(&id).is_some_and(|d| {
                d.accepted
                    && d.evidence
                        .iter()
                        .any(|r| r.path().is_some_and(|p| p.starts_with(PREFIX)))
            }) {
                format!("Qualified · {OPERATION}")
            } else {
                "No qualifying service comparison.".into()
            };
            let path = records::string(w, evidence);
            let details = if path.is_empty() {
                "Run or load the local model.".to_string()
            } else {
                Trial::read(s, &id, &path)
                    .map(|t| summary(&t))
                    .unwrap_or_else(|e| e)
            };
            Ok(format!("{status} · {details}"))
        });
    })
}
