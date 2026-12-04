//! The runs Instinct starts (`World::run`, Content's C-122): the handbook import and the daily
//! habit helper ask the Cell for previews and changes that answer with data. The contract with the
//! Program's adapter, typed, with one source of truth: a component starts a run with
//! [`InstinctRun::spec`]; the adapter (`crates/interface/src/adapter/instinct.rs`) reads the spec with
//! [`InstinctRun::parse`], does the work on the Cell and answers with the reply type named here,
//! which the component reads with `Reply::get`. A reply is plain data: the component writes the text the
//! user reads.

use serde_json::{Value as J, json};
use std::sync::Arc;

/// What the daily habit helper asks for (I45, I46): the local time "HH:MM", the zone, and what to
/// do when the time falls in a clock gap ("shift-forward" | "skip" | "pause") or happens twice
/// ("first" | "second"), as the backend names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitForm {
    pub time: Arc<str>,
    pub zone: Arc<str>,
    pub gap: Gap,
    pub fold: Fold,
}

impl Default for HabitForm {
    fn default() -> HabitForm {
        HabitForm {
            time: "18:00".into(),
            zone: "UTC".into(),
            gap: Gap::ShiftForward,
            fold: Fold::First,
        }
    }
}

/// A time that falls in a clock gap (I46).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    ShiftForward,
    Skip,
    Pause,
}

impl Gap {
    /// The backend's name.
    pub fn name(self) -> &'static str {
        match self {
            Gap::ShiftForward => "shift-forward",
            Gap::Skip => "skip",
            Gap::Pause => "pause",
        }
    }

    fn named(s: &str) -> Option<Gap> {
        [Gap::ShiftForward, Gap::Skip, Gap::Pause]
            .into_iter()
            .find(|g| g.name() == s)
    }

    /// The next choice (I46: shift forward → skip → pause → shift forward).
    pub fn next(self) -> Gap {
        match self {
            Gap::ShiftForward => Gap::Skip,
            Gap::Skip => Gap::Pause,
            Gap::Pause => Gap::ShiftForward,
        }
    }
}

/// A local time that happens twice (I46).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    First,
    Second,
}

impl Fold {
    /// The backend's name.
    pub fn name(self) -> &'static str {
        match self {
            Fold::First => "first",
            Fold::Second => "second",
        }
    }

    fn named(s: &str) -> Option<Fold> {
        [Fold::First, Fold::Second]
            .into_iter()
            .find(|f| f.name() == s)
    }
}

impl HabitForm {
    fn json(&self) -> J {
        json!({ "time": &*self.time, "zone": &*self.zone, "gap": self.gap.name(), "fold": self.fold.name() })
    }

    fn read(v: &J) -> Option<HabitForm> {
        let text = |k: &str| v.get(k).and_then(J::as_str);
        Some(HabitForm {
            time: text("time")?.into(),
            zone: text("zone")?.into(),
            gap: Gap::named(text("gap")?)?,
            fold: Fold::named(text("fold")?)?,
        })
    }
}

/// A run of Instinct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstinctRun {
    /// The handbook import's preview (I32–I35): the Cell compares its own copy of the handbook
    /// with its Records and writes nothing. It ends with an [`ImportPreview`].
    PreviewImport,
    /// The handbook import (I36–I37), of exactly the preview whose fingerprint this is, all or
    /// nothing. Once sent it is not cancelled by a Stop: the run ends, the import may still
    /// finish. It ends with an [`Imported`].
    Import { fingerprint: Arc<str> },
    /// The daily habit's preview (I49–I52). It ends with a [`HabitPreview`].
    PreviewHabit(HabitForm),
    /// The daily habit's import (I54–I56), of exactly the preview whose fingerprint `preview` is.
    /// It ends with a [`HabitImported`].
    ImportHabit { form: HabitForm, preview: Arc<str> },
    /// The task's quantity, followed (I58): the Record whose uid is `record`. Each value is the
    /// run's partial result, a [`HabitTask`], given again when the Cell's data changes it; the
    /// run goes on until it is stopped or forgotten.
    HabitTask { record: Arc<str> },
    /// "Cleaning Room completed" (I59): the quantity of the Record whose uid is `record` set to
    /// exactly 0. It ends with no reply.
    CompleteHabit { record: Arc<str> },
}

/// The key every Instinct spec starts with.
const KEY: &str = "{\"instinct\":";

impl InstinctRun {
    /// The run's spec, as `World::run` sends it.
    pub fn spec(&self) -> String {
        match self {
            InstinctRun::PreviewImport => json!({ "instinct": "preview-import" }),
            InstinctRun::Import { fingerprint } => {
                json!({ "instinct": "import", "fingerprint": &**fingerprint })
            }
            InstinctRun::PreviewHabit(form) => {
                json!({ "instinct": "preview-habit", "form": form.json() })
            }
            InstinctRun::ImportHabit { form, preview } => {
                json!({ "instinct": "import-habit", "form": form.json(), "preview": &**preview })
            }
            InstinctRun::HabitTask { record } => {
                json!({ "instinct": "habit-task", "record": &**record })
            }
            InstinctRun::CompleteHabit { record } => {
                json!({ "instinct": "complete-habit", "record": &**record })
            }
        }
        .to_string()
    }

    /// The run a spec asks for: `None` for another component's spec, an error for one of Instinct's
    /// that does not read.
    pub fn parse(spec: &str) -> Option<Result<InstinctRun, String>> {
        if !spec.starts_with(KEY) {
            return None;
        }
        let read = || -> Option<InstinctRun> {
            let v: J = serde_json::from_str(spec).ok()?;
            let text = |k: &str| v.get(k).and_then(J::as_str).map(Arc::<str>::from);
            Some(match v.get("instinct")?.as_str()? {
                "preview-import" => InstinctRun::PreviewImport,
                "import" => InstinctRun::Import {
                    fingerprint: text("fingerprint")?,
                },
                "preview-habit" => InstinctRun::PreviewHabit(HabitForm::read(v.get("form")?)?),
                "import-habit" => InstinctRun::ImportHabit {
                    form: HabitForm::read(v.get("form")?)?,
                    preview: text("preview")?,
                },
                "habit-task" => InstinctRun::HabitTask {
                    record: text("record")?,
                },
                "complete-habit" => InstinctRun::CompleteHabit {
                    record: text("record")?,
                },
                _ => return None,
            })
        };
        Some(read().ok_or_else(|| "This Instinct request could not be read.".to_string()))
    }
}

/// One Record of a handbook import's preview (I34), its lines already written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRecord {
    pub head: Arc<str>,
    pub slug: Arc<str>,
    pub uid: Arc<str>,
    /// "{amount}[ @{unit}]", or "No quantity".
    pub quantity: Arc<str>,
    /// "is #{concept}", "#{concept} → {object}: {amount} @{unit}", joined by ", ".
    pub assertions: Arc<str>,
    /// The Record's text ("Review text").
    pub body: Arc<str>,
}

/// A handbook import's preview (I34, I35).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreview {
    /// What an import of exactly this preview names.
    pub fingerprint: Arc<str>,
    pub created: u64,
    pub reused: u64,
    /// Any conflict blocks the import.
    pub conflicts: Vec<Arc<str>>,
    pub records: Vec<ImportRecord>,
    /// The handbook Vocabulary's uid, and its concepts and units as (name, uid).
    pub vocabulary: Arc<str>,
    pub concepts: Vec<(Arc<str>, Arc<str>)>,
}

/// A handbook import's result (I37).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Imported {
    pub created: u64,
    pub reused: u64,
}

/// One object of the daily habit (I51): "record" | "frequency" | "rule", with its current name and
/// slug when it exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitObject {
    pub kind: Arc<str>,
    pub uid: Arc<str>,
    pub name: Arc<str>,
    pub slug: Arc<str>,
    pub exists: bool,
}

/// The daily habit's preview (I51, I52).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitPreview {
    pub fingerprint: Arc<str>,
    /// The first occurrence's local date and time, the zone it is in, and the instant in UTC
    /// (RFC 3339, or "unavailable").
    pub first_local: Arc<str>,
    pub zone: Arc<str>,
    pub first_utc: Arc<str>,
    pub objects: Vec<HabitObject>,
    /// The habit was imported before: the preview shows the imported definition.
    pub imported: bool,
    /// The task's quantity, when the Record exists.
    pub quantity: Option<Arc<str>>,
    pub conflicts: Vec<Arc<str>>,
}

/// The daily habit's import (I57): its objects and the task's quantity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitImported {
    pub objects: Vec<HabitObject>,
    pub quantity: Arc<str>,
}

/// The task's quantity now (I58); none: the Record is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitTask {
    pub quantity: Option<Arc<str>>,
}

/// Whether a quantity as the Cell writes it is zero ("0", "0.0", "-0").
pub fn is_zero(quantity: &str) -> bool {
    let q = quantity.trim().trim_start_matches(['-', '+']);
    !q.is_empty() && q.chars().all(|c| c == '0' || c == '.') && q.contains('0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_run_round_trips_and_other_specs_are_not_instincts() {
        let form = HabitForm {
            time: "09:30".into(),
            zone: "America/Sao_Paulo".into(),
            gap: Gap::Pause,
            fold: Fold::Second,
        };
        let all = [
            InstinctRun::PreviewImport,
            InstinctRun::Import {
                fingerprint: "f\"1".into(),
            },
            InstinctRun::PreviewHabit(HabitForm::default()),
            InstinctRun::ImportHabit {
                form,
                preview: "p".into(),
            },
            InstinctRun::HabitTask {
                record: "r_1".into(),
            },
            InstinctRun::CompleteHabit {
                record: "r_1".into(),
            },
        ];
        for run in all {
            assert_eq!(
                InstinctRun::parse(&run.spec()),
                Some(Ok(run.clone())),
                "{}",
                run.spec()
            );
        }
        assert_eq!(InstinctRun::parse(r#"{"life":"simulate"}"#), None);
        assert!(
            matches!(InstinctRun::parse(r#"{"instinct":"import"}"#), Some(Err(_))),
            "an import without its fingerprint does not read"
        );
    }

    #[test]
    fn the_gap_choice_cycles_and_zero_reads_as_the_cell_writes_it() {
        assert_eq!(Gap::ShiftForward.next().next().next(), Gap::ShiftForward);
        assert!(is_zero("0") && is_zero("0.0") && is_zero("-0"));
        assert!(!is_zero("-1") && !is_zero("") && !is_zero("."));
    }
}
