use serde::{Deserialize, Serialize};

use super::{Commit, Configuration, Evidence, Interaction, Request, Runtime, Target};
use crate::json::encoded_len;

const MAX_STEPS: usize = 512;
const MAX_TRACE_BYTES: usize = 1024 * 1024;

#[expect(clippy::exhaustive_enums, reason = "the replay vocabulary is public")]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Event {
    Connect {
        device: String,
        session: String,
    },
    Disconnect {
        device: String,
    },
    Capture {
        device: String,
        enabled: bool,
    },
    Observe {
        evidence: Evidence,
    },
    Interact {
        interaction: Interaction,
    },
    Enqueue {
        request: Request,
    },
    Dispatch,
    Cancel {
        request: String,
    },
    Finish {
        request: String,
        target: Target,
        user: String,
        result: String,
    },
    Blank {
        enabled: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub now_ms: u64,
    pub event: Event,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub workspace: u64,
    pub configuration: Configuration,
    pub steps: Vec<Step>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub accepted: usize,
    pub errors: Vec<(usize, String)>,
    pub commits: Vec<Commit>,
    pub dispatched: Vec<String>,
    pub remaining_observations: usize,
    pub remaining_pointers: usize,
}

impl Trace {
    pub fn run(&self) -> Result<(Runtime, Report), String> {
        if self.workspace == 0
            || self.steps.len() > MAX_STEPS
            || encoded_len(self).map_err(|error| error.to_string())? > MAX_TRACE_BYTES
        {
            return Err("Use a replay of at most 512 events and 1 MiB.".into());
        }
        let workspace = self.workspace;
        let mut runtime = Runtime::new(self.configuration.clone())?;
        let mut accepted = 0;
        let mut errors = Vec::new();
        let mut commits = Vec::new();
        let mut dispatched = Vec::new();
        for (index, Step { now_ms, event }) in self.steps.iter().enumerate() {
            let now_ms = *now_ms;
            let result = runtime.advance(now_ms).and_then(|()| match event {
                Event::Connect { device, session } => runtime.connect(device, session),
                Event::Disconnect { device } => {
                    runtime.disconnect(device);
                    Ok(())
                }
                Event::Capture { device, enabled } => runtime.capture(device, *enabled),
                Event::Observe { evidence } => runtime.observe(workspace, evidence.clone(), now_ms),
                Event::Interact { interaction } => {
                    commits.extend(runtime.interact(workspace, interaction.clone(), now_ms)?);
                    Ok(())
                }
                Event::Enqueue { request } => runtime.enqueue(request.clone(), workspace, now_ms),
                Event::Dispatch => {
                    dispatched.extend(
                        runtime
                            .dispatch(workspace, now_ms)?
                            .into_iter()
                            .map(|r| r.id),
                    );
                    Ok(())
                }
                Event::Cancel { request } => runtime.cancel(request),
                Event::Finish {
                    request,
                    target,
                    user,
                    result,
                } => runtime.finish(request, target, user, result.clone(), now_ms),
                Event::Blank { enabled } => {
                    runtime.blank(*enabled);
                    Ok(())
                }
            });
            match result {
                Ok(()) => accepted += 1,
                Err(error) => errors.push((index, error)),
            }
        }
        let report = Report {
            accepted,
            errors,
            commits,
            dispatched,
            remaining_observations: runtime.observations.len(),
            remaining_pointers: runtime.pointers.len(),
        };
        Ok((runtime, report))
    }
}
