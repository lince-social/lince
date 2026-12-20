//! Recorded solver identities, replay journal and cross-run comparison.
//! Everything in this module can be read with the FMU and tools absent.
use super::{Capture, Deserialize, Report, Serialize, Verdict};
use serde_json::{Value, json};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Versions {
    pub producer: String,
    solver: String,
    host: String,
    method: String,
}

impl Versions {
    pub(super) fn current() -> Self {
        Self {
            producer: super::PRODUCER.into(),
            solver: lince_network_solver::VERSION.into(),
            host: lince_worker::fmi::HOST_VERSION.into(),
            method: "IdealLoad SI + insulated held heat/1".into(),
        }
    }
    pub(super) fn text(&self) -> String {
        format!(
            "{} · lince-network-solver {} · {} · lince-worker {}",
            self.producer, self.solver, self.method, self.host
        )
    }
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

pub(super) fn runtime(r: &Report) -> Result<(), String> {
    let e = &r.experiment;
    let id = &e.initial.model_identifier;
    let version = &r.versions;
    if !digest(&e.sha256)
        || !r.library_digest.strip_prefix("blake3:").is_some_and(digest)
        || !matches!(r.platform.as_str(), "x86_64-linux" | "aarch64-linux")
        || id.is_empty()
        || !id.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
        || e.initial.instantiation_token.is_empty()
        || r.library != lince_worker::fmi::library_member(&r.platform, id)
        || r.version != lince_ailuros_project::fmi::FMI_VERSION
        || !version.producer.starts_with("lince-interface ")
        || !version.producer.ends_with(" · FMI thermal/2")
        || [
            &version.producer,
            &version.solver,
            &version.host,
            &version.method,
        ]
        .iter()
        .any(|v| v.trim().is_empty() || v.len() > 200 || v.chars().any(char::is_control))
        || e.ports.len() != 2
        || e.map.power == e.map.temperature
        || [&e.map.power, &e.map.temperature]
            .into_iter()
            .any(|name| e.ports.get(name).is_none_or(|p| p.is_empty()))
        || r.log.len() > 2048
        || r.log.iter().any(|message| message.len() > 8192)
    {
        return Err("Incomplete FMU, solver identity, port map or warning history".into());
    }
    match (&r.capture, &r.replay) {
        (Capture::Durable, None) => Ok(()),
        (Capture::Live, Some(text)) => journal(r, text, "live"),
        (Capture::None { reason }, Some(text)) if !reason.trim().is_empty() => {
            journal(r, text, &format!("none: {reason}"))
        }
        _ => Err("Missing or conflicting FMU replay record".into()),
    }
}

fn journal(r: &Report, text: &str, mode: &str) -> Result<(), String> {
    let e = &r.experiment;
    if text.len() > 8 * 1024 * 1024 || !text.ends_with('\n') {
        return Err("Invalid FMI replay length or unfinished journal".into());
    }
    let mut lines = text.lines();
    let mut line = || -> Result<Value, String> {
        serde_json::from_str(lines.next().ok_or("Incomplete FMI replay")?)
            .map_err(|e| e.to_string())
    };
    let header = line()?;
    let expected = json!({
        "schema":"ailuros.fmi.replay/1",
        "model":e.model,
        "revision":e.revision,
        "model_identifier":e.initial.model_identifier,
        "instantiation_token":e.initial.instantiation_token,
        "sha256":e.sha256,
        "binary":r.library,
        "platform":r.platform,
        "binary_digest":r.library_digest,
        "ports":e.ports,
        "inputs":[e.map.power],
        "outputs":[e.map.temperature],
        "parameters":e.initial.parameters,
        "start_values":e.initial.declared_starts,
        "initial_inputs":{(e.map.power.clone()):e.initial.inputs.get(&e.map.power)},
        "origin_ns":e.settings.origin_ns.to_string(),
        "communication_ms":e.schedule_ms,
        "capture":mode,
    });
    if expected
        .as_object()
        .unwrap()
        .iter()
        .any(|(k, v)| header.get(k) != Some(v))
    {
        return Err("The replay header differs from the thermal experiment".into());
    }
    for pair in r.trace.points.windows(2) {
        let from = pair[0].at_ns.to_string();
        let to = pair[1].at_ns.to_string();
        if line()? != json!({"set":e.map.power,"at_ns":from,"value":pair[0].watts})
            || line()?
                != json!({"step_from_ns":from,"to_ns":to,"reached_ns":to,"early":false,"event":false})
        {
            return Err(format!("Incomplete replay of the power held at {from} ns"));
        }
    }
    let end = r
        .trace
        .points
        .last()
        .ok_or("Empty thermal run")?
        .at_ns
        .to_string();
    if line()? != json!({"finish_ns":end}) || lines.next().is_some() {
        return Err("The FMI journal did not end at the last recorded point".into());
    }
    Ok(())
}

pub(super) fn messages(r: &Report, page: usize) -> String {
    if r.log.is_empty() {
        return "Worker reported no messages".into();
    }
    let pages = r.log.len().div_ceil(4);
    if page == 0 || page > pages {
        return format!("Choose warning page 1 to {pages}");
    }
    let text = r
        .log
        .iter()
        .skip((page - 1) * 4)
        .take(4)
        .map(|line| {
            line.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("Messages {page}/{pages}\n{text}")
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Difference {
    external: Verdict,
    native_peak_k: f64,
    heat_peak_j: f64,
    accepted: bool,
}
impl Difference {
    fn between(first: &Report, next: &Report) -> Result<Self, String> {
        if first.experiment != next.experiment
            || first.version != next.version
            || first.library != next.library
            || first.library_digest != next.library_digest
            || first.platform != next.platform
        {
            return Err("Repeat the exact archived FMU, binary, settings and schedule".into());
        }
        let a = &first.trace;
        let b = &next.trace;
        let mut native_peak_k = 0_f64;
        let mut heat_peak_j = 0_f64;
        for (p, q) in a.points.iter().zip(&b.points) {
            if p.at_ns != q.at_ns || p.watts.map(f64::to_bits) != q.watts.map(f64::to_bits) {
                return Err(format!("Changed repeat input or clock at {} ns", p.at_ns));
            }
            native_peak_k = native_peak_k.max((p.native_k - q.native_k).abs());
            heat_peak_j = heat_peak_j.max((p.dissipated_j - q.dissipated_j).abs());
        }
        let external =
            Verdict::against(b, a.points.iter().map(|p| p.external_k.unwrap_or(f64::NAN)))?;
        let accepted = external.series_pass
            && external.final_pass
            && native_peak_k <= a.settings.tolerance_k
            && heat_peak_j <= a.settings.source.tolerance_j;
        Ok(Self {
            external,
            native_peak_k,
            heat_peak_j,
            accepted,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Repetition {
    pub runs: Vec<Report>,
    differences: Vec<Difference>,
}
impl Repetition {
    fn differences(first: &[Report], latest: &[Report]) -> Result<Vec<Difference>, String> {
        if latest.len() != first.len() || first.is_empty() {
            return Err("Repeat every planned interval".into());
        }
        first
            .iter()
            .zip(latest)
            .map(|(a, b)| {
                b.verify()?;
                if b.versions != latest[0].versions {
                    return Err("Solver changed during the repeat".into());
                }
                Difference::between(a, b)
            })
            .collect()
    }
    pub(super) fn compare(first: &[Report], runs: Vec<Report>) -> Result<Self, String> {
        let differences = Self::differences(first, &runs)?;
        Ok(Self { runs, differences })
    }
    pub(super) fn verify(&self, first: &[Report]) -> Result<(), String> {
        if self.differences != Self::differences(first, &self.runs)? {
            return Err("The repeat verdict differs from the saved traces".into());
        }
        Ok(())
    }
    pub(super) fn accepted(&self) -> bool {
        self.differences.iter().all(|d| d.accepted)
            && self
                .runs
                .iter()
                .all(|r| r.verdict.series_pass && r.verdict.final_pass)
    }
    pub(super) fn text(&self) -> String {
        self.differences.iter().zip(&self.runs).enumerate().map(|(i,(d,r))|{
            let result=if d.accepted {"within tolerance"} else {"outside tolerance"};
            let native=if r.verdict.series_pass {"passed"} else {"outside tolerance"};
            format!("Repeat {} · {result} · FMU max |Δ| {:.9} K at {} ns · final {:.9} K · native max |Δ| {:.9} K · energy max |Δ| {:.9} J · ±{} K, ±{} J · repeat vs native {native}",
                i+1,d.external.peak_k,d.external.at_ns,d.external.final_error_k,d.native_peak_k,d.heat_peak_j,
                r.trace.settings.tolerance_k,r.trace.settings.source.tolerance_j)
        }).collect::<Vec<_>>().join("\n")
    }
}
