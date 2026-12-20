//! Bind a saved study to an occurrence and the exact file reviewed.
//! View-local probes are deliberately absent from room checkpoints.
use super::*;
use lince_ailuros_project::{fidelity::nested, session::Session};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Battery,
    Heat,
    Sensor,
    Assertion,
    Study {
        name: String,
        digest: String,
        signals_only: bool,
    },
}

#[derive(Default)]
pub(crate) struct Requests {
    active: Vec<Consumer>,
    studies: BTreeMap<String, Request>,
}

fn source<'a>(
    s: &'a Session,
    name: &str,
) -> Result<&'a lince_ailuros_project::session::Staged, String> {
    super::super::studies::name(name)?;
    let path = format!("experiments/{name}.json");
    s.sources()
        .get(&path)
        .ok_or_else(|| format!("Missing bound study {path}"))
}

impl Request {
    fn from_study(
        s: &Session,
        index: usize,
        name: &str,
        release: bool,
    ) -> Result<(Self, Consumer), String> {
        let f = source(s, name)?;
        let outputs = experiment_outputs(&f.bytes)?;
        if release && (outputs.is_empty() || outputs.iter().any(|v| v != "light")) {
            return Err(format!(
                "Keep the circuit for {name} · it requires {}",
                outputs.join(", ")
            ));
        }
        let request = Self::Study {
            name: name.into(),
            digest: f.digest.clone(),
            signals_only: release,
        };
        let c = Consumer::Experiment {
            id: experiment_id(index, name),
            outputs,
        };
        Ok((request, c))
    }
    fn consumer(&self, s: &Session, index: usize) -> Result<Consumer, String> {
        Ok(match self {
            Self::Battery => Consumer::Device {
                id: battery_id(index),
                outputs: vec!["current".into()],
            },
            Self::Heat => Consumer::Device {
                id: heat_id(index),
                outputs: vec!["heat".into()],
            },
            Self::Sensor => Consumer::Sensor {
                id: sensor_id(index),
                offscreen: true,
                outputs: vec!["light".into()],
            },
            Self::Assertion => Consumer::Assertion {
                id: assertion_id(index),
                outputs: vec!["internal current".into()],
            },
            Self::Study {
                name, signals_only, ..
            } => {
                let (current, consumer) = Self::from_study(s, index, name, *signals_only)?;
                if &current != self {
                    return Err(format!("Review changes to {name} and bind the study again"));
                }
                consumer
            }
        })
    }
}

impl Requests {
    pub(crate) fn read(
        s: &Session,
        copies: &[super::super::lamps::CopyState],
    ) -> Result<Self, String> {
        let mut out = Self::default();
        for (i, copy) in copies.iter().enumerate() {
            let mut seen = BTreeSet::new();
            if copy.requests.len() > 128 {
                return Err("Too many requests on a lamp".into());
            }
            for r in &copy.requests {
                let c = r.consumer(s, i)?;
                if !seen.insert(c.id().to_owned()) {
                    return Err(format!("Repeated consumer {}", c.id()));
                }
                if let Request::Study { .. } = r {
                    out.studies.insert(c.id().to_string(), r.clone());
                }
                out.active.push(c);
            }
        }
        Ok(out)
    }
    pub(crate) fn apply(self, detail: &Detail) {
        detail.consumers.replace(self.active);
        detail.studies.replace(self.studies);
        detail.study_hold.take();
    }
}

impl Detail {
    pub(crate) fn saved_requests(&self, s: &Session, index: usize) -> Result<Vec<Request>, String> {
        let studies = self.studies.borrow();
        let prefix = format!("{} ", copy_object(index));
        let mut saved = Vec::new();
        for c in self
            .consumers
            .borrow()
            .iter()
            .filter(|c| c.id().starts_with(&prefix))
        {
            let r = match c {
                Consumer::Meter { .. } => continue,
                Consumer::Sensor { .. } => Request::Sensor,
                Consumer::Assertion { .. } => Request::Assertion,
                Consumer::Device { id, .. } if *id == battery_id(index) => Request::Battery,
                Consumer::Device { id, .. } if *id == heat_id(index) => Request::Heat,
                Consumer::Experiment { id, .. } => {
                    studies.get(id).ok_or("Unreviewed saved study")?.clone()
                }
                _ => return Err(format!("Unknown consumer {}", c.id())),
            };
            if &r.consumer(s, index)? != c {
                return Err(format!("Changed request {}", c.id()));
            }
            saved.push(r);
        }
        if saved.len() > 128 {
            return Err("Keep at most 128 requests per lamp".into());
        }
        Ok(saved)
    }

    pub(super) fn bind_study(
        &self,
        s: &Session,
        index: usize,
        name: &str,
        signals_only: bool,
    ) -> Result<Consumer, String> {
        let (r, c) = Request::from_study(s, index, name, signals_only)?;
        let mut studies = self.studies.borrow_mut();
        if signals_only {
            match studies.get(c.id()) {
                Some(Request::Study { digest, .. }) if digest == &source(s, name)?.digest => (),
                _ => return Err(format!("Bind the current version of {name} first")),
            }
        }
        studies.insert(c.id().to_string(), r);
        Ok(c)
    }
    // A study may change or be attached after the switch to a timer.
    // Passive inspection probes can wait for their explicit override.
    // Persistent loads and assertions may never advance on missing data.
    pub(crate) fn watch_studies(
        &self,
        session: &Session,
        lamps: &super::super::lamps::Lamps,
    ) -> Option<String> {
        let consumers = self.consumers.try_borrow().ok()?;
        let studies = self.studies.try_borrow().ok()?;
        let problem = consumers.iter().find_map(|c| {
            if matches!(c, Consumer::Meter { .. }) {
                return None;
            }
            let id = c.id();
            let index = id
                .split_whitespace()
                .nth(1)?
                .parse::<usize>()
                .ok()?
                .checked_sub(1)?;
            lamps.due(index)?;
            let equivalent = lamps.equivalent(index);
            if matches!(c, Consumer::Experiment { .. }) {
                let Some(Request::Study {
                    name,
                    digest,
                    signals_only,
                }) = studies.get(id)
                else {
                    return Some(format!("Review the binding of {id}"));
                };
                if !source(session, name).is_ok_and(|file| &file.digest == digest) {
                    return Some(format!("Review changes to {name} and bind the study again"));
                }
                if !equivalent && !*signals_only {
                    return Some(format!(
                        "{id} still requires terminals. Review signal-only use or run in detail."
                    ));
                }
            }
            c.outputs()
                .iter()
                .find(|q| q.as_str() != "light" && !(equivalent && q.as_str() == "current"))
                .map(|q| {
                    format!("{id} needs {q}. Select a model that supplies it before resuming.")
                })
        });
        let mut held = self.study_hold.borrow_mut();
        if *held == problem {
            return None;
        }
        *held = problem.clone();
        problem
    }

    pub(crate) fn studies_ready(&self) -> Result<(), String> {
        self.study_hold.borrow().clone().map_or(Ok(()), Err)
    }

    pub(crate) fn retire_from(&self, keep: usize) {
        let retain = |id: &str| {
            id.split_whitespace()
                .nth(1)
                .and_then(|i| i.parse::<usize>().ok())
                .is_some_and(|i| i <= keep)
        };
        self.consumers.borrow_mut().retain(|c| retain(c.id()));
        self.studies.borrow_mut().retain(|key, _| retain(key));
        if self.entered.get().is_some_and(|i| i >= keep) {
            self.entered.set(None);
            self.temporary.take();
            self.requested.set(false);
        }
    }
}

pub(crate) fn allowed(
    shared: &super::super::Shared,
    index: usize,
    equivalent: bool,
) -> Result<(), String> {
    let detail = &shared.work.detail;
    let consumers = detail.consumers.borrow();
    may_return(&consumers, index, equivalent)?;
    let session = shared.session.borrow();
    let mut named = BTreeSet::new();
    let mut released = BTreeSet::new();
    for r in detail.saved_requests(&session, index)? {
        if let Request::Study {
            name, signals_only, ..
        } = r
        {
            let id = experiment_id(index, &name);
            named.insert(id.clone());
            if signals_only {
                released.insert(id);
            }
        }
    }
    if !equivalent {
        nested::releases(
            &resolve(&consumers, index)?,
            &copy_object(index),
            &named,
            &released,
        )
        .map_err(|e| format!("{e}. Use Approve signal-only study for a light-only experiment."))?;
        if !named.is_subset(&released) {
            return Err("A bound study still needs its electrical terminals".into());
        }
    }
    Ok(())
}

impl Requests {
    pub(crate) fn check(&self, lamps: &super::super::lamps::Lamps) -> Result<(), String> {
        for index in 0..lamps.len() {
            if lamps.due(index).is_none() {
                continue;
            }
            let equivalent = lamps.equivalent(index);
            may_return(&self.active, index, equivalent)?;
            if !equivalent
                && let Some(id) = self.studies.iter().find_map(|(id, r)| {
                    (id.starts_with(&format!("copy {} ", index + 1))
                        && matches!(
                            r,
                            Request::Study {
                                signals_only: false,
                                ..
                            }
                        ))
                    .then_some(id)
                })
            {
                return Err(format!("Review {id} before removing its terminals"));
            }
        }
        Ok(())
    }
    pub(crate) fn current(s: &Session, detail: &Detail, count: usize) -> Result<Self, String> {
        let mut snapshot = Self::default();
        for index in 0..count {
            for r in detail.saved_requests(s, index)? {
                let c = r.consumer(s, index)?;
                if let Request::Study { .. } = r {
                    snapshot.studies.insert(c.id().to_string(), r);
                }
                snapshot.active.push(c);
            }
        }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::ailuros_project::lamps::{Circuit, Lamps};
    use lince_ailuros_package::Role;
    use lince_ailuros_project::session::Seed;

    #[test]
    fn a_running_substitute_loses_consent_on_the_first_study_edit() {
        let scratch = tempfile::tempdir().unwrap();
        let (mut session, _) =
            Session::new_project_in(scratch.path(), "room", Seed::Sheet).unwrap();
        let mut lamps = Lamps::new(Circuit::BLINK);
        let i = lamps.add_timed(0);
        let detail = Detail::new();
        let study = |plus: &str| {
            serde_json::to_vec(&serde_json::json!({
            "id": "signal", "model":"blink", "version":"1",
            "inputs":{}, "initial":{},
            "time":{"origin":"run start","unit":"ns","interpolation":"constant"},
            "solver":"native-mixed", "tolerances":{"relative":0.01,"absolute":{}, "max_step_ns":1000},
            "stimuli":[], "probes":[{"name":"light", "plus":plus, "unit":"1"}], "expected":{}
        })).unwrap()
        };
        const PATH: &str = "experiments/signal.json";
        session
            .stage_source(PATH, study("light"), Role::Source)
            .unwrap();
        let request = detail.bind_study(&session, i, "signal", false).unwrap();
        detail.consumers.borrow_mut().push(request);
        assert!(detail.watch_studies(&session, &lamps).is_some());
        assert!(detail.studies_ready().is_err());
        let approved = detail.bind_study(&session, i, "signal", true).unwrap();
        assert_eq!(detail.consumers.borrow()[0], approved);
        assert!(detail.watch_studies(&session, &lamps).is_none());
        detail.studies_ready().unwrap();
        session
            .stage_source(PATH, study("SENSE"), Role::Source)
            .unwrap();
        assert!(
            detail
                .watch_studies(&session, &lamps)
                .unwrap()
                .contains("Review changes")
        );
        assert!(detail.saved_requests(&session, i).is_err());
        assert!(detail.bind_study(&session, i, "signal", true).is_err());
        let internal = detail.bind_study(&session, i, "signal", false).unwrap();
        detail.consumers.borrow_mut()[0] = internal;
        lamps.set_equivalent(i, true).unwrap();
        assert!(
            detail
                .watch_studies(&session, &lamps)
                .unwrap()
                .contains("SENSE")
        );
        lamps.detail(i, 0).unwrap();
        assert!(detail.watch_studies(&session, &lamps).is_none());
        detail.studies_ready().unwrap();
    }
}
