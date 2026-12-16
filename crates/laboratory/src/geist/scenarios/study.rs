//! Operator data reaches the same independent owners as built-in examples.
//! The generic numeric experiment carries no reference answers or study id.
use super::{bridge, chair, portable};
use crate::geist::runtime::{VisitPlan, Will};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) fn arguments() -> Value {
    let named = crate::geist_owner_arguments!(Study {
        "trace" => Trace {experiment:portable::Experiment,frames:Vec<portable::Frame>},
        "signals" => Signals {plan:VisitPlan,wills:Vec<Will>},
        "crossing" => Crossing {stream:bridge::Stream,policy:Option<bridge::Policy>,
            placements:Option<Vec<bridge::Placement>>,offsets_m:Vec<f64>,removed:Vec<u64>},
        "contact" => Contact {design:chair::Design,response:chair::Response,pushes:Vec<chair::Push>},
        "contact_trace" => ContactTrace {samples:Vec<chair::Point>,step_ns:u64},
    });
    crate::geist_owner_arguments!(tuple Study {
        "drawing" => Drawing(input:portable::Drawing),
        "area" => Area(input:crate::geist::runtime::AreaStudy),
        "experiment" => Experiment(input:portable::Experiment),
        "transfer" => Transfer(input:Box<portable::Transfer>),
        "repair" => Repair(input:chair::Spares),
    } in named)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Study {
    Drawing(portable::Drawing),
    Area(crate::geist::runtime::AreaStudy),
    Experiment(portable::Experiment),
    Transfer(Box<portable::Transfer>),
    Trace {
        experiment: portable::Experiment,
        frames: Vec<portable::Frame>,
    },
    Signals {
        plan: VisitPlan,
        wills: Vec<Will>,
    },
    Crossing {
        stream: bridge::Stream,
        policy: Option<bridge::Policy>,
        placements: Option<Vec<bridge::Placement>>,
        offsets_m: Vec<f64>,
        removed: Vec<u64>,
    },
    Contact {
        design: chair::Design,
        response: chair::Response,
        pushes: Vec<chair::Push>,
    },
    Repair(chair::Spares),
    ContactTrace {
        samples: Vec<chair::Point>,
        step_ns: u64,
    },
}

impl Study {
    pub fn evaluate(self) -> Result<Value, String> {
        let run = |experiment: portable::Experiment| -> Result<Value, String> {
            let report = portable::run(&experiment, || false)?;
            Ok(json!({"experiment":experiment, "report":report}))
        };
        match self {
            Self::Drawing(data) => run(data.resolve()?),
            Self::Area(data) => data.evaluate(),
            Self::Experiment(data) => run(data),
            Self::Transfer(spec) => run((*spec).bind()?),
            Self::Trace { experiment, frames } => {
                experiment.validate()?;
                Ok(json!({"verdicts":portable::score(&experiment, &frames)?}))
            }
            Self::Signals { plan, wills } => {
                if wills.is_empty() || wills.len() > 6 || plan.end_ns > 15_000_000_000 {
                    return Err("Use one to six controllers over at most 15 seconds".into());
                }
                let mut results = Vec::with_capacity(wills.len());
                for will in wills {
                    let trial = super::compare(will, plan.clone())?;
                    results.push(json!({
                        "will":will, "ordinary":trial.ordinary.left, "actual":trial.actual.left,
                        "difference_ns":trial.difference_ns, "work_j":trial.actual.work_j,
                        "matched_cycles":trial.actual.matched_cycles, "synchronous":trial.actual.synchronous,
                        "checkpoint_equal":trial.checkpoint_equal, "replay_equal":trial.replay_equal,
                        "samples":trial.actual.visit.samples.iter().step_by(20).collect::<Vec<_>>(),
                    }));
                }
                Ok(json!({"plan":plan, "comparisons":results}))
            }
            Self::Crossing { stream, policy, placements, offsets_m, removed } => {
                let (arrangement, comparisons) = bridge::inspect_crossing(
                    &stream, policy, placements, &offsets_m, &removed,
                )?;
                let mut result = json!({"stream":stream, "arrangement":arrangement, "removed":removed,
                    "columns":["requested","restraints_released"],"traversals":comparisons});
                if let Some(policy) = policy && !removed.is_empty() {
                    result["replanned"] = json!(bridge::replan(&stream, policy, &offsets_m, &removed)?);
                }
                Ok(result)
            }
            Self::Contact { design, response, pushes } => {
                if pushes.is_empty() || pushes.len() > 32 {
                    return Err("Select one to 32 load and floor cases".into());
                }
                let mut results = Vec::with_capacity(pushes.len());
                for push in pushes {
                    let (trial, assisted, withdrawn) = chair::inspect_push(design, push, response)?;
                    results.push(json!({"evidence":trial,"assisted":assisted,"withdrawn":withdrawn,
                        "stable":trial.resolved && trial.assisted.stable(),
                        "stable_without_help":trial.resolved && trial.withdrawn.stable()}));
                }
                Ok(json!({"design":design,"response":response,"comparisons":results}))
            }
            Self::Repair(stock) => Ok(json!(chair::with_stock(stock)?)),
            Self::ContactTrace { samples, step_ns } => {
                let score = chair::score_trace(&samples, step_ns)?;
                Ok(json!({"score":score,"sampled_limits_pass":score.stable(),
                    "scope":"Sampled evidence only. Simulate the design at refined steps for a continuous claim."}))
            }
        }
    }
}
