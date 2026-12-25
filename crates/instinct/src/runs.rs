use serde_json::{Value as J, json};
use std::sync::Arc;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    ShiftForward,
    Skip,
    Pause,
}

impl Gap {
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

    pub fn next(self) -> Gap {
        match self {
            Gap::ShiftForward => Gap::Skip,
            Gap::Skip => Gap::Pause,
            Gap::Pause => Gap::ShiftForward,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    First,
    Second,
}

impl Fold {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstinctRun {
    Resolve { reference: Arc<str> },
    PreviewImport,
    Import { fingerprint: Arc<str> },
    PreviewHabit(HabitForm),
    ImportHabit { form: HabitForm, preview: Arc<str> },
    HabitTask { record: Arc<str> },
    CompleteHabit { record: Arc<str> },
}

const KEY: &str = "{\"instinct\":";

impl InstinctRun {
    pub fn spec(&self) -> String {
        match self {
            InstinctRun::Resolve { reference } => {
                json!({ "instinct": "resolve", "reference": &**reference })
            }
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

    pub fn parse(spec: &str) -> Option<Result<InstinctRun, String>> {
        if !spec.starts_with(KEY) {
            return None;
        }
        let read = || -> Option<InstinctRun> {
            let v: J = serde_json::from_str(spec).ok()?;
            let text = |k: &str| v.get(k).and_then(J::as_str).map(Arc::<str>::from);
            Some(match v.get("instinct")?.as_str()? {
                "resolve" => InstinctRun::Resolve {
                    reference: text("reference")?,
                },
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRecord {
    pub head: Arc<str>,
    pub slug: Arc<str>,
    pub uid: Arc<str>,
    pub quantity: Arc<str>,
    pub assertions: Arc<str>,
    pub body: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreview {
    pub fingerprint: Arc<str>,
    pub created: u64,
    pub reused: u64,
    pub conflicts: Vec<Arc<str>>,
    pub records: Vec<ImportRecord>,
    pub vocabulary: Arc<str>,
    pub concepts: Vec<(Arc<str>, Arc<str>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Imported {
    pub created: u64,
    pub reused: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitObject {
    pub kind: Arc<str>,
    pub uid: Arc<str>,
    pub name: Arc<str>,
    pub slug: Arc<str>,
    pub exists: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitPreview {
    pub fingerprint: Arc<str>,
    pub first_local: Arc<str>,
    pub zone: Arc<str>,
    pub first_utc: Arc<str>,
    pub objects: Vec<HabitObject>,
    pub imported: bool,
    pub quantity: Option<Arc<str>>,
    pub conflicts: Vec<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitImported {
    pub objects: Vec<HabitObject>,
    pub quantity: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HabitTask {
    pub quantity: Option<Arc<str>>,
}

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
            InstinctRun::Resolve {
                reference: Arc::from("test-slug"),
            },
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
