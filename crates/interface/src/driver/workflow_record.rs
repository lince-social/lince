//! Capture operator-delimited intervals in the running desktop. No polling and
//! no synthetic traffic. The operator supplies identity, workload and observations.
use crate::store::{ComponentKinds, Entry};
use lince_content::{
    reactive::RtExt,
    rows::NodeKind,
    style::{LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use lince_scene::{Text, Value};
use lince_stage::stage::presentation_meter::Deadlines;
use lince_workspace::model::StoreGroup;
use serde::{Deserialize, Serialize};
#[cfg(feature = "measure")]
use std::sync::mpsc;
use std::{cell::RefCell, rc::Rc};

pub const ENTRY: Entry = Entry {
    kind: "workspace.workflow_record",
    name: "Workspace measurements",
    description: "Record cold, warm and mixed workflow intervals with fixed inputs and limits.",
    size: [760., 820.],
    group: StoreGroup::Castles,
};
const KEY: &str = "workspace.intervals.v1";
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.intervals.seeded",
    seed_ops: |_, _| vec![],
    declare: |w, item, kind, title, settings, pid, _| {
        if kind != ENTRY.kind {
            return false;
        }
        let previous = settings.iter().find_map(|(k, v)| match v {
            Value::Bytes(bytes) if k.as_ref() == KEY => Some(bytes.clone()),
            _ => None,
        });
        let scope = w.kept_scope(item);
        let saved = w.within(scope, |w| w.signal(previous));
        crate::saving::watch(
            w,
            item,
            pid,
            settings,
            Rc::new(move |w, _| {
                w.peek(saved)
                    .flatten()
                    .map(|b| vec![(KEY.into(), Value::Bytes(b))])
                    .unwrap_or_default()
            }),
        );
        let caption = title.to_owned();
        let active = Rc::new(RefCell::new(None::<Interval>));
        w.add_item(
            item,
            title,
            Rc::new(move |w, item, root| {
                let body = look::castle_frame(w, root, &caption);
                if w.is_inert(item) {
                    look::label(w, body, look::SMALL, look::INK, ENTRY.description);
                    return;
                }
                let body = w.node(body, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fill(1.)).gap(5.).scroll_y(), Visual::NONE);
                let records = w.peek(saved).flatten();
                let rows = match records
                    .as_deref()
                    .map(serde_json::from_slice::<Vec<Row>>)
                    .transpose()
                {
                    Ok(r) => r.unwrap_or_default(),
                    Err(_) => {
                        look::label(
                            w,
                            body,
                            look::SMALL,
                            look::INK,
                            "Unreadable measurement history. Original data retained.",
                        );
                        return;
                    }
                };
                let rows = Rc::new(RefCell::new(rows));
                let profile = look::field(
                    w,
                    body,
                    "Park profile, hardware, build and revision",
                    rows.borrow()
                        .first()
                        .map_or("", |r| r.scope.profile.as_str()),
                    512,
                );
                let owner = look::field(w, body, "Workflow owner", "", 128);
                let line = look::wrap_row(w, body);
                let id = look::field(w, line, "Workflow 1–10", "1", 2);
                let scale = look::field(w, line, "Scale 1, 10 or 100", "1", 3);
                let memory = look::field(w, line, "Session limit in MiB", "8192", 8);
                let slowdown = look::field(w, line, "Maximum mixed / warm", "1.25", 12);
                let inputs = look::field(
                    w,
                    body,
                    "Input revision list, posting and occurrence counts",
                    "",
                    2048,
                );
                let contract = look::field(w, body, "Contract and expected observations", "", 2048);
                let read_scope = move |w: &World, rows: &[Row], phase: &str| {
                    let spec = [profile, owner, id, scale, memory, slowdown, inputs, contract]
                        .map(|f| look::field_text(w, f));
                    Scope::parse(spec, rows, phase)
                };
                let restore = move |w: &mut World, s: &Scope| {
                    w.set_field_text(profile, &s.profile);
                    w.set_field_text(owner, &s.owner);
                    w.set_field_text(id, &s.id.to_string());
                    w.set_field_text(scale, &s.scale.to_string());
                    w.set_field_text(memory, &s.memory_mib.to_string());
                    w.set_field_text(slowdown, &s.max_slowdown.to_string());
                    w.set_field_text(inputs, &s.inputs);
                    w.set_field_text(contract, &s.contract);
                };
                // A pending interval survives a view rebuild, even before its first Cold
                // row is in the history. Keep the form on that interval until it ends.
                let initial = match active.borrow().as_ref() {
                    Some(interval) => {
                        restore(w, interval.scope());
                        interval.description()
                    }
                    None => Text::from(
                        "Start a phase, perform the workflow, then stop and record observations.",
                    ),
                };
                let status = w.signal(initial);
                let bar = look::wrap_row(w, body);
                let history = rows.clone();
                let pending = active.clone();
                look::button(w, bar, "Restore workflow settings", move |w| {
                    if let Some(interval) = pending.borrow().as_ref() {
                        restore(w, interval.scope());
                        w.set(status, interval.description());
                        return;
                    }
                    let key = (
                        look::field_text(w, id).parse::<u8>().ok(),
                        look::field_text(w, scale).parse::<u8>().ok(),
                    );
                    let history = history.borrow();
                    let Some(s) = history
                        .iter()
                        .map(|row| &row.scope)
                        .find(|s| key == (Some(s.id), Some(s.scale)))
                    else {
                        w.set(status, "No history for this workflow and scale.".into());
                        return;
                    };
                    restore(w, s);
                    w.set(status, "Restored the original inputs and limits.".into());
                });
                look::paragraph(w, body, look::SMALL, look::INK, "60 Hz · ≥99% on time · median Stage CPU ≤1 ms · press to flip p95 ≤33 ms · no continuous wake source at rest");
                let line = look::wrap_row(w, body);
                let metrics = ["Refresh Hz", "Stage CPU p50 ms", "Input p95 ms", "Continuous rest sources"]
                    .map(|name| look::field(w, line, name, "", 16));
                let observations =
                    look::field(w, body, "Observed values and concurrent activity", "", 2048);
                let failed = look::field(w, body, "Failed assertions, or none", "", 2048);
                let evidence = move || metrics.into_iter().chain([observations, failed]);
                // Keep unfinished text only with its stopped interval. Cleanup runs
                // before these fields are released, so even partial numbers survive
                // a rebuild without ever entering the saved or exported history.
                if let Some(Interval::Stopped { draft, .. }) = active.borrow_mut().as_mut() {
                    for (field, value) in evidence().zip(draft.drain(..)) {
                        w.set_field_text(field, &value);
                    }
                }
                let pending = active.clone();
                w.on_cleanup(move |w| {
                    if let Some(Interval::Stopped { draft, .. }) = pending.borrow_mut().as_mut() {
                        *draft = evidence()
                            .map(|f| w.field_text(f).unwrap_or_default().to_owned())
                            .collect();
                    }
                });
                // Readings belong to a single attempt. The fields are editable even
                // while idle, so a successful start also drops any unassigned input.
                let clear_observations = move |w: &mut World| {
                    for field in evidence() {
                        w.set_field_text(field, "");
                    }
                };
                for phase in ["Cold", "Warm", "Mixed"] {
                    let (active, rows) = (active.clone(), rows.clone());
                    look::button(w, bar, phase, move |w| {
                        if active.borrow().is_some() {
                            w.set(status, "Stop and record the active phase first.".into());
                            return;
                        }
                        match read_scope(w, &rows.borrow(), phase) {
                            Ok(scope) => {
                                clear_observations(w);
                                let interval = Interval::start(scope, phase);
                                w.set(status, interval.description());
                                *active.borrow_mut() = Some(interval);
                            }
                            Err(e) => w.set(status, e.into()),
                        }
                    });
                }
                let clock = active.clone();
                look::button(w, bar, "Stop interval", move |w| {
                    let mut state = clock.borrow_mut();
                    if let Some(Interval::Running(start)) = state.as_ref() {
                        let interval = Interval::Stopped {
                            sample: start.stop(),
                            draft: Vec::new(),
                        };
                        w.set(status, interval.description());
                        *state = Some(interval);
                    }
                });
                let cancel = active.clone();
                look::button(w, bar, "Discard interval", move |w| {
                    cancel.borrow_mut().take();
                    clear_observations(w);
                    w.set(status, "Interval discarded.".into());
                });
                let clock = active.clone();
                let record = rows.clone();
                look::button(w, body, "Record observations", move |w| {
                    let mut state = clock.borrow_mut();
                    let Some(Interval::Stopped { sample, .. }) = state.as_mut() else {
                        w.set(status, "Stop the interval first.".into());
                        return;
                    };
                    if !read_scope(w, &record.borrow(), &sample.phase)
                        .is_ok_and(|s| s == sample.scope)
                    {
                        w.set(
                            status,
                            "Settings changed. Restore workflow settings or discard this interval.".into(),
                        );
                        return;
                    }
                    sample.observed_limits = match Observed::read(metrics.map(|f| look::field_text(w, f))) {
                        Ok(readings) => readings,
                        Err(e) => {
                            w.set(status, e.into());
                            return;
                        }
                    };
                    sample.observations = look::field_text(w, observations);
                    sample.failures = look::field_text(w, failed);
                    if sample.observations.is_empty() || sample.failures.is_empty() {
                        w.set(status, "Record the observations and any failures.".into());
                        return;
                    }
                    let mut rows = record.borrow_mut();
                    rows.push(sample.clone());
                    let Ok(data) = serde_json::to_vec(&*rows) else {
                        rows.pop();
                        w.set(status, "Could not encode interval.".into());
                        return;
                    };
                    if data.len() > 2 << 20 {
                        rows.pop();
                        w.set(
                            status,
                            "History exceeds 2 MiB. Export it and start a new recorder.".into(),
                        );
                        return;
                    }
                    #[cfg(feature = "measure")]
                    let marker = w.ext::<MeasureMarkers>().map(|out| (out, MeasureMarker::from_row(sample)));
                    *state = None;
                    let message = summary(&rows);
                    drop(rows);
                    w.set(saved, Some(data.into()));
                    #[cfg(feature = "measure")]
                    let message = if let Some((out, marker)) = marker
                        && !marker.is_some_and(|m| out.0.try_send(m).is_ok())
                    {
                        format!("{message} · Saved without a trace marker.")
                    } else {
                        message
                    };
                    w.set(status, message.into());
                    clear_observations(w);
                });
                let output = look::field(w, body, "New report file", "", 4096);
                look::button(w, body, "Export measurements", move |w| {
                    let Some(bytes) = w.peek(saved).flatten() else {
                        w.set(status, "No intervals recorded.".into());
                        return;
                    };
                    let path = crate::place_form::path(&look::field_text(w, output));
                    w.job(
                        move || -> Result<(), String> {
                            use std::io::Write;
                            let dir = path
                                .parent()
                                .filter(|d| !d.as_os_str().is_empty())
                                .unwrap_or(std::path::Path::new("."));
                            let mut tmp =
                                tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
                            tmp.write_all(&bytes)
                                .and_then(|_| tmp.as_file().sync_all())
                                .map_err(|e| e.to_string())?;
                            tmp.persist_noclobber(path).map_err(|e| e.to_string())?;
                            Ok(())
                        },
                        move |w, result| {
                            if w.peek(status).is_some() {
                                w.set(
                                    status,
                                    result.map_or_else(Text::from, |_| {
                                        Text::from("Exported measurements.")
                                    }),
                                );
                            }
                        },
                    );
                });
                look::status(w, body, "Workflow status", move |w| w.get(status));
                look::status(w, body, "Last recorded interval", move |w| {
                    let _ = w.get(saved);
                    summary(&rows.borrow()).into()
                });
            }),
        );
        true
    },
};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Scope {
    profile: String,
    owner: String,
    id: u8,
    scale: u8,
    memory_mib: u64,
    max_slowdown: f64,
    inputs: String,
    contract: String,
    input_digest: String,
    contract_digest: String,
}
impl Scope {
    fn parse(
        [profile, owner, id, scale, limit, ratio, inputs, contract]: [String; 8],
        rows: &[Row],
        phase: &str,
    ) -> Result<Self, String> {
        if [&profile, &owner, &inputs, &contract]
            .iter()
            .any(|s| s.is_empty())
        {
            return Err("Identify the profile, owner, inputs and contract.".into());
        }
        let id = id
            .parse::<u8>()
            .ok()
            .filter(|v| (1..=10).contains(v))
            .ok_or("Choose workflow 1–10.")?;
        let scale = scale
            .parse::<u8>()
            .ok()
            .filter(|v| matches!(v, 1 | 10 | 100))
            .ok_or("Use 1, 10 or 100.")?;
        let memory_mib = limit
            .parse::<u64>()
            .ok()
            .filter(|&v| v > 0)
            .ok_or("Set a positive memory limit.")?;
        let max_slowdown = ratio
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.)
            .ok_or("Set a positive slowdown limit.")?;
        let digest = |s: &str| blake3::hash(s.as_bytes()).to_hex().to_string();
        let scope = Self {
            profile,
            owner,
            id,
            scale,
            memory_mib,
            max_slowdown,
            input_digest: digest(&inputs),
            contract_digest: digest(&contract),
            inputs,
            contract,
        };
        let same = |r: &&Row| r.scope.id == id && r.scope.scale == scale;
        if rows.iter().any(|r| r.scope.profile != scope.profile)
            || rows.iter().filter(same).any(|r| r.scope != scope)
        {
            return Err("Profile, owner, inputs, contract or limits changed. Use the original values or another recorder.".into());
        }
        if rows.iter().filter(same).any(|r| r.phase == phase) {
            return Err("This phase is already recorded.".into());
        }
        if phase != "Cold"
            && !rows
                .iter()
                .filter(same)
                .any(|r| r.phase == if phase == "Warm" { "Cold" } else { "Warm" })
        {
            return Err("Record cold, warm and mixed phases in order.".into());
        }
        Ok(scope)
    }
}

/// One half-open interval `[t0, t1)` on the monotonic clock the Stage trace uses, with the Stage's
/// deadline counts over it. Every recorded interval is accounted this way: the ten workflows here,
/// and Ailuros's own workloads in the test report (`super::ailuros_project::workload`).
#[derive(Clone, Copy)]
pub(crate) struct Accounting {
    at_ns: lince_wire::Ns,
    frames: Deadlines,
}

/// What an interval accounted: its bounds, its length and the callbacks on time, late and unknown.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Accounted {
    pub(crate) t0_ns: lince_wire::Ns,
    pub(crate) t1_ns: lince_wire::Ns,
    pub(crate) ms: f64,
    pub(crate) on_time: u64,
    pub(crate) late: u64,
    pub(crate) unknown: u64,
}

impl Accounting {
    /// The interval begins now: the deadline counts first, then the clock.
    pub(crate) fn begin() -> Self {
        Self {
            frames: Deadlines::now(),
            // A virtual circuit clock can jump a minute in one step.
            // Frame callbacks and user-visible elapsed time use CLOCK_MONOTONIC.
            at_ns: lince_wire::time::real_ns(),
        }
    }

    /// The interval ends now: the clock first, then the deadline counts since the beginning.
    pub(crate) fn end(&self) -> Accounted {
        let end_ns = lince_wire::time::real_ns();
        let f = self.frames.elapsed();
        Accounted {
            t0_ns: self.at_ns,
            t1_ns: end_ns,
            ms: end_ns.saturating_sub(self.at_ns) as f64 / 1e6,
            on_time: f.on_time,
            late: f.late,
            unknown: f.unknown,
        }
    }
}

struct Start {
    scope: Scope,
    phase: &'static str,
    interval: Accounting,
    #[cfg(feature = "measure")]
    process: crate::window::measure::ProcSample,
}
enum Interval {
    Running(Start),
    Stopped { sample: Row, draft: Vec<String> },
}
impl Interval {
    fn scope(&self) -> &Scope {
        match self {
            Self::Running(start) => &start.scope,
            Self::Stopped { sample, .. } => &sample.scope,
        }
    }

    fn description(&self) -> Text {
        match self {
            Self::Running(start) => format!(
                "15.W{:02} · {} · {}× running",
                start.scope.id, start.phase, start.scope.scale
            )
            .into(),
            Self::Stopped { sample: row, .. } => {
                let peak = row
                    .session_peak_kib
                    .map_or_else(|| "unmeasured".into(), |n| format!("{n} KiB"));
                format!(
                    "15.W{:02} · {} · {}× · {:.2} ms · session high water {peak}. Record observations.",
                    row.scope.id, row.phase, row.scope.scale, row.ms
                ).into()
            }
        }
    }

    fn start(scope: Scope, phase: &'static str) -> Self {
        Self::Running(Start {
            scope,
            phase,
            #[cfg(feature = "measure")]
            process: crate::window::measure::ProcSample::take(),
            interval: Accounting::begin(),
        })
    }
}
/// Operator readings from the matching trace, kept separate from the live counters.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Observed {
    refresh_hz: Option<f64>,
    stage_cpu_p50_ms: Option<f64>,
    input_p95_ms: Option<f64>,
    continuous_rest_sources: Option<f64>,
}
impl Observed {
    fn read(fields: [String; 4]) -> Result<Self, &'static str> {
        let mut measured = [None; 4];
        for (i, text) in fields.iter().enumerate() {
            if text.trim().is_empty() {
                continue;
            }
            let n = text
                .trim()
                .parse::<f64>()
                .map_err(|_| "Use numeric measurements or leave unmeasured fields empty.")?;
            if !n.is_finite() || n < 0. || (i == 0 && n == 0.) || (i == 3 && n.fract() != 0.) {
                return Err("Check the refresh rate, durations and whole count of rest sources.");
            }
            if i == 1 && n == 0. {
                return Err("Zero Stage CPU means no measurement. Leave the field empty.");
            }
            measured[i] = Some(n);
        }
        let [
            refresh_hz,
            stage_cpu_p50_ms,
            input_p95_ms,
            continuous_rest_sources,
        ] = measured;
        Ok(Self {
            refresh_hz,
            stage_cpu_p50_ms,
            input_p95_ms,
            continuous_rest_sources,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Row {
    #[serde(default)]
    observed_limits: Observed,
    scope: Scope,
    phase: String,
    ms: f64,
    // The Stage trace uses the same monotonic clock and half-open interval [t0, t1).
    // Keep measured bounds through a later save in an ordinary build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    t0_ns: Option<lince_wire::Ns>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    t1_ns: Option<lince_wire::Ns>,
    session_peak_kib: Option<u64>,
    on_time: u64,
    late: u64,
    unknown: u64,
    observations: String,
    failures: String,
    #[serde(default)]
    process: serde_json::Value,
}

/// Only the current session's accepted intervals enter its Stage report. Keep operator
/// text and identity in the explicitly exported measurements.
#[cfg(feature = "measure")]
#[derive(Debug, Serialize)]
pub(crate) struct MeasureMarker {
    pub(crate) id: u8,
    pub(crate) scale: u8,
    pub(crate) phase: &'static str,
    pub(crate) input_digest: String,
    pub(crate) contract_digest: String,
    pub(crate) t0_ns: lince_wire::Ns,
    pub(crate) t1_ns: lince_wire::Ns,
}

#[cfg(feature = "measure")]
impl MeasureMarker {
    fn from_row(row: &Row) -> Option<Self> {
        Some(Self {
            id: row.scope.id,
            scale: row.scope.scale,
            phase: match row.phase.as_str() {
                "Cold" => "Cold",
                "Warm" => "Warm",
                "Mixed" => "Mixed",
                _ => return None,
            },
            input_digest: row.scope.input_digest.clone(),
            contract_digest: row.scope.contract_digest.clone(),
            t0_ns: row.t0_ns?,
            t1_ns: row.t1_ns?,
        })
    }
}

#[cfg(feature = "measure")]
pub(crate) struct MeasureMarkers(mpsc::SyncSender<MeasureMarker>);

#[cfg(feature = "measure")]
impl MeasureMarkers {
    pub(crate) fn channel() -> (Self, mpsc::Receiver<MeasureMarker>) {
        // Ten workflows, three scales and three phases. Content never waits on the report.
        let (tx, rx) = mpsc::sync_channel(10 * 3 * 3);
        (Self(tx), rx)
    }
}

impl Start {
    fn stop(&self) -> Row {
        let a = self.interval.end();
        let session_peak_kib = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|v| {
                v.lines().find_map(|l| {
                    l.strip_prefix("VmHWM:")?
                        .split_whitespace()
                        .next()?
                        .parse()
                        .ok()
                })
            });
        Row {
            observed_limits: Observed::default(),
            scope: self.scope.clone(),
            phase: self.phase.into(),
            ms: a.ms,
            t0_ns: cfg!(feature = "measure").then_some(a.t0_ns),
            t1_ns: cfg!(feature = "measure").then_some(a.t1_ns),
            session_peak_kib,
            on_time: a.on_time,
            late: a.late,
            unknown: a.unknown,
            observations: String::new(),
            failures: String::new(),
            #[cfg(feature = "measure")]
            process: crate::window::measure::ProcSample::take().since(&self.process),
            #[cfg(not(feature = "measure"))]
            process: serde_json::Value::Null,
        }
    }
}
fn summary(rows: &[Row]) -> String {
    let Some(last) = rows.last() else {
        return "No measurements recorded.".into();
    };
    let mut issues = Vec::new();
    let mut slowdown = String::new();
    for row in rows.iter().filter(|r| r.scope == last.scope) {
        if row.failures != "none" {
            issues.push(format!("{} · {}", row.phase, row.failures));
        }
        let m = &row.observed_limits;
        for (name, value, limit) in [
            ("Stage CPU p50", m.stage_cpu_p50_ms.filter(|v| *v > 0.), 1.),
            ("Press to flip p95", m.input_p95_ms, 33.),
            ("Continuous rest sources", m.continuous_rest_sources, 0.),
        ] {
            match value {
                Some(v) if v > limit => {
                    issues.push(format!("{} · {name} exceeds {limit}", row.phase))
                }
                None => issues.push(format!("{} · {name} unmeasured", row.phase)),
                _ => {}
            }
        }
        let total = u128::from(row.on_time) + u128::from(row.late);
        if m.refresh_hz != Some(60.) || total == 0 || row.unknown > 0 {
            issues.push(format!(
                "{} · 60 Hz callback evidence incomplete",
                row.phase
            ));
        } else if 100 * u128::from(row.on_time) < 99 * total {
            issues.push(format!("{} · below 99% of callbacks on time", row.phase));
        }
        match row.session_peak_kib {
            None => issues.push("Memory unmeasured".into()),
            Some(n) if n > row.scope.memory_mib.saturating_mul(1024) => {
                issues.push("Memory limit exceeded".into())
            }
            _ => {}
        }
    }
    if last.phase == "Mixed" {
        if last.ms > 0.
            && let Some(warm) = rows
                .iter()
                .find(|r| r.scope == last.scope && r.phase == "Warm" && r.ms > 0.)
        {
            let ratio = last.ms / warm.ms;
            slowdown = format!(" · mixed / warm {ratio:.3}×");
            if ratio > last.scope.max_slowdown {
                issues.push("Slowdown limit exceeded".into());
            }
        } else {
            issues.push("Slowdown unmeasured. Warm and Mixed intervals must be positive.".into());
        }
    }
    let details = if issues.is_empty() {
        String::new()
    } else {
        format!(" · {}", issues.join(" · "))
    };
    format!(
        "{} intervals · 15.W{:02} · {}× · {} {:.2} ms · callbacks only · {} on time / {} late / {} unknown{slowdown}{details} · Check the trace for distinct targets and skipped frames.",
        rows.len(),
        last.scope.id,
        last.scope.scale,
        last.phase,
        last.ms,
        last.on_time,
        last.late,
        last.unknown
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::Lod,
    };
    use lince_scene::Pid;

    const PROFILE: &str = "Park profile, hardware, build and revision";
    const ID: &str = "Workflow 1–10";
    const SCALE: &str = "Scale 1, 10 or 100";
    const INPUTS: &str = "Input revision list, posting and occurrence counts";
    const CONTRACT: &str = "Contract and expected observations";
    const EVIDENCE: [&str; 6] = [
        "Refresh Hz",
        "Stage CPU p50 ms",
        "Input p95 ms",
        "Continuous rest sources",
        "Observed values and concurrent activity",
        "Failed assertions, or none",
    ];

    fn recorder(settings: &[(Text, Value)]) -> StageDouble {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1400., 1600.]);
        assert!((COMPONENTS.declare)(
            stage.w(),
            1,
            ENTRY.kind,
            ENTRY.name,
            settings,
            Pid::generate(),
            0
        ));
        stage.place(1, [0., 0.], [1300., 1500.], Lod::Live);
        stage.attach();
        stage
    }

    fn set(stage: &mut StageDouble, name: &str, value: &str) {
        let field = stage.find(Role::TextInput, name).expect(name);
        stage.w().set_field_text(field, value);
    }

    fn fill(stage: &mut StageDouble, readings: [&str; 6]) {
        for (name, value) in EVIDENCE.into_iter().zip(readings) {
            set(stage, name, value);
        }
    }

    fn assert_readings(stage: &StageDouble, expected: [&str; 6]) {
        for (name, value) in EVIDENCE.into_iter().zip(expected) {
            let field = stage.find(Role::TextInput, name).expect(name);
            assert_eq!(stage.c.w.field_text(field), Some(value), "{name}");
        }
    }

    fn assert_empty(stage: &StageDouble) {
        assert_readings(stage, [""; 6]);
    }

    fn rebuild(stage: &mut StageDouble) {
        stage.w().release_item(1);
        stage.w().build_item(1);
        stage.pump();
    }

    fn click(stage: &mut StageDouble, button: &str) {
        stage.pump();
        stage.click(Role::Button, button).unwrap();
    }

    fn status(stage: &StageDouble) -> &str {
        let label = stage.find(Role::Label, "Workflow status").unwrap();
        &stage.c.w.rows.text[&label].text
    }

    fn export(stage: &mut StageDouble) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("measurements.json");
        set(stage, "New report file", path.to_str().unwrap());
        click(stage, "Export measurements");
        assert_eq!(status(stage), "Exported measurements.");
        std::fs::read(path).unwrap()
    }

    fn configure(stage: &mut StageDouble) {
        set(stage, PROFILE, "fixture");
        set(stage, "Workflow owner", "Ada");
        set(stage, INPUTS, "revision A");
        set(stage, CONTRACT, "same selection");
    }

    fn sample(phase: &'static str) -> Row {
        let scope = Scope::parse(
            ["Park", "Ada", "1", "1", "8192", "1.25", "rev", "edit"].map(str::to_owned),
            &[],
            "Cold",
        )
        .unwrap();
        let Interval::Running(start) = Interval::start(scope, phase) else {
            unreachable!()
        };
        let mut row = start.stop();
        row.observed_limits = Observed::read(["60", "1", "33", "0"].map(str::to_owned)).unwrap();
        row.on_time = 99;
        row.late = 1;
        row.unknown = 0;
        row.session_peak_kib = Some(8192 * 1024);
        row.observations = "edit retained".into();
        row.failures = "none".into();
        row
    }

    #[test]
    fn bounds_match_the_stage_clock_and_old_rows_stay_unbounded() {
        let before = lince_wire::now_ns();
        let row = sample("Cold");
        let after = lince_wire::now_ns();
        let mut json = serde_json::to_value(&row).unwrap();
        if cfg!(feature = "measure") {
            let t0 = json["t0_ns"].as_u64().unwrap();
            let t1 = json["t1_ns"].as_u64().unwrap();
            assert!(before <= t0 && t0 <= t1 && t1 <= after);
            assert_eq!(row.ms, (t1 - t0) as f64 / 1e6);
        } else {
            assert!(json.get("t0_ns").is_none() && json.get("t1_ns").is_none());
        }
        let fields = json.as_object_mut().unwrap();
        fields.remove("t0_ns");
        fields.remove("t1_ns");
        let old: Row = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(old).unwrap(), json);
        json["t0_ns"] = 100.into();
        json["t1_ns"] = 200.into();
        let measured: Row = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(measured).unwrap(), json);
    }

    #[cfg(feature = "measure")]
    #[test]
    fn markers_cover_only_newly_accepted_intervals_and_omit_operator_text() {
        let cold = sample("Cold");
        let saved = serde_json::to_vec(&[cold]).unwrap();
        let mut stage = recorder(&[(KEY.into(), Value::Bytes(saved.into()))]);
        let (markers, receiver) = MeasureMarkers::channel();
        stage.w().set_ext(Rc::new(markers));
        rebuild(&mut stage);
        click(&mut stage, "Restore workflow settings");
        click(&mut stage, "Warm");
        click(&mut stage, "Stop interval");
        click(&mut stage, "Discard interval");
        click(&mut stage, "Warm");
        click(&mut stage, "Stop interval");
        click(&mut stage, "Record observations");
        assert_eq!(status(&stage), "Record the observations and any failures.");
        assert!(receiver.try_recv().is_err());
        fill(&mut stage, ["60", "1", "33", "0", "private notes", "none"]);
        click(&mut stage, "Record observations");
        let marker = receiver.try_recv().unwrap();
        let rows: Vec<Row> = serde_json::from_slice(&export(&mut stage)).unwrap();
        assert_eq!(rows.len(), 2);
        let warm = &rows[1];
        assert_eq!(
            serde_json::to_value(marker).unwrap(),
            serde_json::json!({
                "id": 1, "scale": 1, "phase": "Warm",
                "input_digest": warm.scope.input_digest,
                "contract_digest": warm.scope.contract_digest,
                "t0_ns": warm.t0_ns.unwrap(), "t1_ns": warm.t1_ns.unwrap(),
            })
        );
        assert!(receiver.try_recv().is_err());
    }

    #[cfg(feature = "measure")]
    #[test]
    fn a_full_marker_channel_keeps_the_saved_interval() {
        let mut stage = recorder(&[]);
        let (sender, _receiver) = mpsc::sync_channel(0);
        stage.w().set_ext(Rc::new(MeasureMarkers(sender)));
        configure(&mut stage);
        click(&mut stage, "Cold");
        click(&mut stage, "Stop interval");
        fill(&mut stage, ["60", "1", "33", "0", "observed", "none"]);
        click(&mut stage, "Record observations");
        assert!(status(&stage).contains("Saved without a trace marker."));
        let rows: Vec<Row> = serde_json::from_slice(&export(&mut stage)).unwrap();
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn callbacks_do_not_prove_the_frame_deadline_or_a_missing_cpu_sample() {
        let mut row = sample("Cold");
        let report = |row: &Row| summary(std::slice::from_ref(row));
        let at_limit = report(&row);
        assert!(at_limit.contains("callbacks only"));
        assert!(at_limit.contains("distinct targets and skipped frames"));
        assert!(!at_limit.contains("exceed") && !at_limit.contains("below 99%"));
        row.late += 1;
        assert!(report(&row).contains("below 99% of callbacks on time"));
        row.unknown = 1;
        assert!(report(&row).contains("callback evidence incomplete"));
        row.unknown = 0;
        row.on_time = 0;
        row.late = 0;
        assert!(report(&row).contains("callback evidence incomplete"));
        assert!(Observed::read(["60", "0", "33", "0"].map(str::to_owned)).is_err());
        row.observed_limits.stage_cpu_p50_ms = Some(0.);
        assert!(report(&row).contains("Stage CPU p50 unmeasured"));
    }

    #[test]
    fn slowdown_requires_two_positive_durations_and_respects_the_limit() {
        let mut rows = [sample("Cold"), sample("Warm"), sample("Mixed")];
        rows[1].ms = 100.;
        rows[2].ms = 125.;
        let report = summary(&rows);
        assert!(report.contains("mixed / warm 1.250×"));
        assert!(!report.contains("Slowdown limit exceeded"));
        rows[2].ms = 125.01;
        assert!(summary(&rows).contains("Slowdown limit exceeded"));
        for (warm, mixed) in [(100., 0.), (0., 125.)] {
            rows[1].ms = warm;
            rows[2].ms = mixed;
            assert!(summary(&rows).contains("Slowdown unmeasured"));
        }
    }

    #[test]
    fn a_pending_interval_keeps_its_settings_until_recorded_or_discarded() {
        let mut stage = recorder(&[]);
        configure(&mut stage);
        set(&mut stage, ID, "7");
        set(&mut stage, SCALE, "10");
        set(&mut stage, "Maximum mixed / warm", "1.5");
        click(&mut stage, "Cold");
        let draft = ["60", "1e", "20", "0", "selection retained ", "none"];
        for state in ["running", "Record observations."] {
            rebuild(&mut stage);
            assert!(status(&stage).ends_with(state));
            for (name, expected) in [
                (ID, "7"),
                (SCALE, "10"),
                ("Maximum mixed / warm", "1.5"),
                (INPUTS, "revision A"),
            ] {
                let field = stage.find(Role::TextInput, name).unwrap();
                assert_eq!(stage.c.w.field_text(field), Some(expected), "{name}");
            }
            if state == "running" {
                click(&mut stage, "Stop interval");
                fill(&mut stage, draft);
            }
        }
        assert_readings(&stage, draft);
        click(&mut stage, "Export measurements");
        assert_eq!(status(&stage), "No intervals recorded.");
        click(&mut stage, "Record observations");
        assert!(status(&stage).starts_with("Use numeric measurements"));
        set(&mut stage, "Stage CPU p50 ms", "1");
        set(&mut stage, ID, "8");
        click(&mut stage, "Record observations");
        assert!(status(&stage).starts_with("Settings changed."));
        click(&mut stage, "Restore workflow settings");
        set(&mut stage, INPUTS, "revision B");
        click(&mut stage, "Record observations");
        assert!(status(&stage).starts_with("Settings changed."));
        click(&mut stage, "Restore workflow settings");
        click(&mut stage, "Record observations");
        rebuild(&mut stage);
        assert_empty(&stage);
        let rows: Vec<Row> = serde_json::from_slice(&export(&mut stage)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].scope.id, rows[0].scope.scale), (7, 10));
        assert_eq!(rows[0].scope.inputs, "revision A");
        assert_eq!(rows[0].observations, "selection retained");
    }

    #[test]
    fn all_workflows_restore_their_own_inputs_and_limits_after_each_phase() {
        let mut stage = recorder(&[]);
        for (phase_index, phase) in ["Cold", "Warm", "Mixed"].into_iter().enumerate() {
            for id in 1..=10 {
                for scale in [1, 10, 100] {
                    set(&mut stage, ID, &id.to_string());
                    set(&mut stage, SCALE, &scale.to_string());
                    if phase == "Cold" {
                        configure(&mut stage);
                        set(&mut stage, "Workflow owner", &format!("owner {id}"));
                        set(&mut stage, INPUTS, &format!("revision {id}-{scale}"));
                        set(&mut stage, CONTRACT, &format!("contract {id}"));
                        set(
                            &mut stage,
                            "Session limit in MiB",
                            &(4096 + scale).to_string(),
                        );
                        set(&mut stage, "Maximum mixed / warm", &format!("1.{id:02}"));
                    } else {
                        click(&mut stage, "Restore workflow settings");
                    }
                    click(&mut stage, phase);
                    assert_eq!(
                        status(&stage),
                        format!("15.W{id:02} · {phase} · {scale}× running")
                    );
                    click(&mut stage, "Stop interval");
                    // One missing reading must stay visible for its own comparison
                    // and must not contaminate the other scales or workflows.
                    let incomplete = id == 7 && scale == 10;
                    let cpu = if incomplete && phase == "Cold" {
                        ""
                    } else {
                        "1"
                    };
                    fill(&mut stage, ["60", cpu, "33", "0", "fixture", "none"]);
                    click(&mut stage, "Record observations");
                    assert_eq!(
                        status(&stage).contains("Cold · Stage CPU p50 unmeasured"),
                        incomplete
                    );
                }
            }
            let saved = export(&mut stage);
            let rows: Vec<Row> = serde_json::from_slice(&saved).unwrap();
            assert_eq!(rows.len(), (phase_index + 1) * 30);
            for (i, row) in rows[phase_index * 30..].iter().enumerate() {
                let id = (i / 3 + 1) as u8;
                let scale = [1_u8, 10, 100][i % 3];
                assert_eq!(row.phase, phase);
                assert_eq!((row.scope.id, row.scope.scale), (id, scale));
                assert_eq!(row.scope.owner, format!("owner {id}"));
                assert_eq!(row.scope.inputs, format!("revision {id}-{scale}"));
                assert_eq!(row.scope.contract, format!("contract {id}"));
                assert_eq!(row.scope.memory_mib, 4096 + u64::from(scale));
                assert_eq!(
                    row.scope.max_slowdown,
                    format!("1.{id:02}").parse::<f64>().unwrap()
                );
                assert!(row.scope == rows[i].scope);
            }
            drop(stage);
            stage = recorder(&[(KEY.into(), Value::Bytes(saved.as_slice().into()))]);
            assert_eq!(export(&mut stage), saved);
        }
    }

    #[test]
    fn discarded_readings_cannot_follow_a_warm_retry_into_the_mixed_comparison() {
        let mut stage = recorder(&[]);
        configure(&mut stage);
        click(&mut stage, "Cold");
        click(&mut stage, "Stop interval");
        fill(&mut stage, ["60", "1", "20", "0", "initial", "none"]);
        click(&mut stage, "Record observations");
        let saved = export(&mut stage);
        drop(stage);

        // Recreate the Castle from its saved bytes, including its scope and phase order.
        let mut stage = recorder(&[(KEY.into(), Value::Bytes(saved.as_slice().into()))]);
        click(&mut stage, "Restore workflow settings");
        click(&mut stage, "Warm");
        click(&mut stage, "Stop interval");
        let draft = ["60", "3", "50", "2", "abandoned", "failed"];
        fill(&mut stage, draft);
        rebuild(&mut stage);
        assert_readings(&stage, draft);
        assert_eq!(export(&mut stage), saved);
        click(&mut stage, "Discard interval");
        assert_empty(&stage);

        set(&mut stage, INPUTS, "revision B");
        fill(&mut stage, ["75", "4", "80", "1", "idle", "none"]);
        click(&mut stage, "Warm");
        assert!(status(&stage).contains("inputs, contract or limits changed"));
        click(&mut stage, "Restore workflow settings");
        click(&mut stage, "Warm");
        click(&mut stage, "Stop interval");
        assert_empty(&stage);
        click(&mut stage, "Record observations");
        assert_eq!(status(&stage), "Record the observations and any failures.");

        fill(&mut stage, ["60", "0.5", "21", "0", "retry", "none"]);
        click(&mut stage, "Record observations");
        assert_empty(&stage);
        click(&mut stage, "Mixed");
        click(&mut stage, "Stop interval");
        fill(&mut stage, ["60", "0.7", "23", "0", "concurrent", "none"]);
        click(&mut stage, "Record observations");
        let message = status(&stage).to_owned();
        let rows: Vec<Row> = serde_json::from_slice(&export(&mut stage)).unwrap();
        let [cold, warm, mixed] = rows.as_slice() else {
            panic!("expected three recorded phases, found {}", rows.len());
        };
        assert_eq!(cold.phase, "Cold");
        assert_eq!(warm.phase, "Warm");
        assert_eq!(mixed.phase, "Mixed");
        assert!(cold.scope == warm.scope && warm.scope == mixed.scope);
        assert_eq!(warm.scope.inputs, "revision A");
        assert_eq!(warm.observations, "retry");
        assert_eq!(warm.failures, "none");
        assert_eq!(warm.observed_limits.input_p95_ms, Some(21.));
        assert_eq!(mixed.observations, "concurrent");
        assert!(warm.ms > 0.);
        let ratio = mixed.ms / warm.ms;
        assert!(
            message.contains(&format!("mixed / warm {ratio:.3}×")),
            "{message}"
        );
        assert_eq!(message.contains("Slowdown limit exceeded"), ratio > 1.25);
    }
}
