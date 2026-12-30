use super::{Stop, preferences::Review};
use crate::scene_doc::network::Backend;
use lince_laboratory::geist::{
    Digest,
    adoption::{Branch, Product},
    archive::{self, Selection},
    digest,
    goals::{self, Draft, Freedom, Session},
    learning::{Study, feedback::Preference, teaching::Lesson},
    matrix::Matrix,
    runtime::{VisitTrial, Will},
    scenarios::chair::Floor,
    short, site, wind,
    worker::{self, Capture, Evidence, Subject},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum Choice {
    Welcome,
    Shy,
    Playful,
    Careful,
    Communicating,
    Area,
    Wind,
    Clock,
    Engineering,
    Demonstrate,
    Train,
    Reinforce,
    Karma,
    Import,
    Forecast,
    Bell,
    Household,
    Hillside,
    Construction,
    Miracle,
    Bridge,
    Chair,
    Tank,
}

impl Choice {
    pub const MENU: &'static [(&'static str, Self)] = &[
        ("Welcome", Self::Welcome),
        ("Shy", Self::Shy),
        ("Playful", Self::Playful),
        ("Synchronize", Self::Careful),
        ("Four flashes", Self::Communicating),
        ("Live Area", Self::Area),
        ("Wind", Self::Wind),
        ("Working clock", Self::Clock),
        ("Inspect design", Self::Engineering),
        ("Demonstrate", Self::Demonstrate),
        ("Train swing", Self::Train),
        ("Reinforce", Self::Reinforce),
        ("Fit Karma", Self::Karma),
        ("Import example", Self::Import),
        ("Forecast", Self::Forecast),
        ("Plan bell", Self::Bell),
        ("Furnished hillside", Self::Household),
        ("Hillside", Self::Hillside),
        ("Build in order", Self::Construction),
        ("Allow exceptions", Self::Miracle),
        ("Bridge", Self::Bridge),
        ("Chair", Self::Chair),
        ("Wait for rain", Self::Tank),
    ];

    fn subject(self) -> Subject {
        match self {
            Self::Welcome => Subject::room(Will::Welcome),
            Self::Shy => Subject::room(Will::Shy),
            Self::Playful => Subject::room(Will::Playful),
            Self::Careful => Subject::room(Will::Careful),
            Self::Communicating => Subject::room(Will::Communicating),
            Self::Area => Subject::Area,
            Self::Wind => Subject::Wind,
            Self::Clock => Subject::Clock,
            Self::Engineering => Subject::Engineering,
            Self::Demonstrate => Subject::Learn(Study::Demonstrate { target_degrees: 20 }),
            Self::Train | Self::Reinforce => Subject::Learn(Study::Swing {
                seed: 7,
                epochs: 4,
                reinforcement: matches!(self, Self::Reinforce),
            }),
            Self::Karma => Subject::Learn(Study::Wind),
            Self::Import => Subject::Learn(Study::ImportExample),
            Self::Forecast => Subject::Learn(Study::Forecast { updates: 2000 }),
            Self::Bell => Subject::Learn(Study::Bell),
            Self::Household => Subject::Household(Box::default()),
            Self::Hillside | Self::Construction | Self::Miracle => {
                let mode = match self {
                    Self::Construction => site::Mode::Sequential,
                    Self::Miracle => site::Mode::Supernatural,
                    _ => site::Mode::Direct,
                };
                Subject::Site(Box::new(site::Study {
                    mode,
                    ..Default::default()
                }))
            }
            Self::Bridge => Subject::Bridge,
            Self::Chair => Subject::Chair,
            Self::Tank => Subject::Tank,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Condition {
    Tile,
    Timber,
    HardTile,
    HardTimber,
    Reference,
    Reversed,
    Shifted,
}

impl Condition {
    pub fn gust(self) -> Option<(usize, wind::Gust)> {
        match self {
            Self::Reference => Some((0, wind::Gust::Reference)),
            Self::Reversed => Some((1, wind::Gust::Reversed)),
            Self::Shifted => Some((2, wind::Gust::Shifted)),
            _ => None,
        }
    }

    pub fn push(self) -> Option<(Floor, bool)> {
        match self {
            Self::Tile => Some((Floor::Tile, false)),
            Self::Timber => Some((Floor::Timber, false)),
            Self::HardTile => Some((Floor::Tile, true)),
            Self::HardTimber => Some((Floor::Timber, true)),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum Action {
    Control(super::control::Edit),
    Select(Choice),
    RunStudy(Choice),
    ShowCondition(Condition),
    Observe,
    Restrict,
    All,
    Run,
    Preview,
    Fork,
    Pause,
    Resume,
    Release,
    Evidence,
    Compare,
    Vote(Preference),
    Matrix,
    Public,
    Next,
    Keep,
    Reopen,
    Replay,
    Undo,
    Discard,
    MissingTree,
    Trace,
    Inventory(String),
    Hand {
        sign: i8,
        periods: String,
    },
    Rewind(String),
    Recover(String),
    ResetHand(String),
    UseHand,
    TuneRule {
        stiffness: String,
        damping: String,
        sense_wind: bool,
    },
    SetLimits {
        trials: String,
        steps: String,
        wall: String,
    },
    Redeploy,
    Continue,
    Epoch,
    Patch(String),
    Edit(goals::Edit),
    Ramp {
        start: String,
        end: String,
        tolerance: String,
    },
    Source(String),
    Fiote {
        person: String,
        thread: String,
        brief: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suggestion {
    study: Choice,
    #[serde(default)]
    plots: Option<Plots>,
    #[serde(default)]
    pair: Option<wind::Proposal>,
    #[serde(default)]
    torque_only: bool,
    #[serde(default)]
    edits: Vec<goals::Edit>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plots {
    bounds: String,
    sun: String,
}

impl Plots {
    fn apply(self, study: &mut site::Study) -> Result<(), String> {
        let limits = self.bounds.split_whitespace().map(str::parse::<usize>)
            .collect::<Result<Vec<_>,_>>()
            .map_err(|_|"Use whole metres for west, south, east and north")?;
        let [west,south,east,north]: [usize;4] = limits.try_into()
            .map_err(|_|"Enter four bounds in metres")?;
        if west>=east || south>=north || east>study.size[0] || north>study.size[1] {
            return Err("Choose a rectangle within the survey".into());
        }
        let hours = self.sun.trim().parse::<f64>().ok()
            .filter(|v| (0.0..=24.).contains(v)).ok_or("Choose 0 to 24 hours of garden sun")?;
        study.sites.retain(|&[x,y]| x>=west && y>=south && x+4<=east && y+4<=north);
        if study.sites.is_empty() {
            return Err("No surveyed house plot fits inside this rectangle".into());
        }
        study.brief.min_hours = hours;
        Ok(())
    }
}

fn narrow(s: &Subject, draft: &mut Draft) -> Result<(), String> {
    let selected = s
        .offer()?
        .actions
        .into_iter()
        .filter(|a| a.action == goals::Action::Torque)
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Err("The selection does not offer torque.".into());
    }
    draft.edit(goals::Edit::Restrict(Freedom::Only(
        selected.into_iter().collect(),
    )));
    Ok(())
}

fn patch(text: &str) -> Result<(Subject, Draft), String> {
    if text.len() > 8192 {
        return Err("Draft too large.".into());
    }
    let answer: Suggestion =
        serde_json::from_str(text).map_err(|e| format!("Invalid draft · {e}"))?;
    let mut subject = match (answer.study, answer.pair) {
        (Choice::Wind, Some(pair)) => Subject::WindTrial(pair),
        (choice, None) => choice.subject(),
        _ => return Err("Only Wind accepts a design and controller pair".into()),
    };
    if let Some(plots) = answer.plots {
        let Subject::Site(s) = &mut subject else {
            return Err("Choose a hillside study before limiting plots".into());
        };
        plots.apply(s)?;
    }
    let mut draft = subject.draft();
    if !answer.edits.is_empty() {
        let edits = serde_json::to_vec(&answer.edits).map_err(|e| e.to_string())?;
        draft = draft.from_fiote(&edits)?;
    }
    if answer.torque_only {
        narrow(&subject, &mut draft)?;
    }
    subject.resolve(draft.clone())?;
    Ok((subject, draft))
}

const LOCAL: &[u8] = b"geist/1/local-operator";

pub(super) struct Studio {
    workshop: super::control::Workshop,
    controls_visible: bool,
    dir: PathBuf,
    backend: Option<Backend>,
    subject: Subject,
    draft: Draft,
    edit_revision: u64,
    session: Option<Session>,
    result: Option<Capture>,
    parent: Option<Digest>,
    index: usize,
    condition: Option<Condition>,
    review_pairs: Option<Review>,
    evidence: Option<(String, usize, Digest)>,
    matrix: Matrix,
    lesson: Lesson,
    inventory: Option<(String, usize)>,
    fork: Option<Vec<u8>>,
    paused: bool,
}

impl Studio {
    pub fn new(dir: PathBuf, backend: Option<Backend>) -> Self {
        let subject = Choice::Welcome.subject();
        Self {
            dir,
            workshop: super::control::Workshop::default(),
            controls_visible: false,
            backend,
            draft: subject.draft(),
            edit_revision: 0,
            subject,
            session: None,
            result: None,
            parent: None,
            review_pairs: None,
            lesson: Lesson::default(),
            matrix: Matrix::new(utils::build_info::revision()),
            evidence: None,
            inventory: None,
            index: 0,
            condition: None,
            fork: None,
            paused: false,
        }
    }

    pub(super) fn rule(&self) -> std::sync::Arc<str> {
        self.workshop.rule()
    }
    pub(super) fn timeline(&self) -> Option<std::sync::Arc<super::view::Timeline>> {
        if self.review_pairs.as_ref().is_some_and(Review::pending) {
            return None;
        }
        if self.controls_visible {
            return self.workshop.timeline();
        }
        super::view::prepare(self.result.as_ref()?, self.index, self.condition)
    }

    fn preview(&self) -> Result<String, String> {
        let experiment = self.subject.resolve(self.draft.clone())?;
        let offer = experiment.offer();
        let actions: Vec<_> = offer
            .actions
            .iter()
            .filter(|a| experiment.allowed(a, offer))
            .map(|a| a.action)
            .collect();
        let (trials, steps) = self
            .session
            .as_ref()
            .map_or((self.draft.budget.trials, self.draft.budget.steps), |s| {
                (s.remaining().trials, s.remaining().steps)
            });
        let note = match &self.subject {
            Subject::Room { plan, will } => format!(
                "{will:?} · left angle and rate, right read-only · {} events · {:.2} s",
                plan.events.len(),
                plan.end_ns as f64 * 1e-9
            ),
            Subject::Lesson(lesson) => lesson.summary(),
            Subject::Rule {
                stiffness,
                damping,
                sense_wind,
            } => format!(
                "Karma · {stiffness} N·m/rad · {damping} N·m·s/rad · wind input {sense_wind} · 20 ms hold · ±0.5 N·m"
            ),
            Subject::Wind | Subject::WindTrial(_) => {
                "Bob in fixed gravity · below 3° and 0.12 rad/s · 2–10 s · free reversal · ±0.5 N·m · 10 cm pivot radius".into()
            }
            Subject::Clock => {
                "Frame and moving bob · 9 cycles · period within 1% · amplitude within 5%".into()
            }
            Subject::Household(s) | Subject::Site(s) => format!(
                "{:?} · {} surveyed trees · {} protected · {} candidate sites · ≥{:.2} h garden sun",
                s.mode,
                s.trees.len(),
                s.trees.iter().filter(|t| t.protected).count(),
                s.sites.len(), s.brief.min_hours
            ),
            _ => format!(
                "Subject · {}",
                offer.roles.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
        };
        let note = if let Some(target) = self.draft.targets.first() {
            format!(
                "{note}\n{} angle targets · first {:.2}° → {:.2}° ± {:.2}°",
                self.draft.targets.len(),
                target.knots[0].1.to_degrees(),
                target.knots.last().ok_or("Missing knot")?.1.to_degrees(),
                target.tolerance.to_degrees()
            )
        } else {
            note
        };
        let reservation = self.subject.cost(&experiment)?;
        let planned = reservation.steps;
        let mb = reservation.bytes / (1 << 20);
        let milliseconds = reservation.wall_ms.min(self.draft.budget.wall_ms);
        Ok(format!(
            "Draft {} · {:?}\n{note}\nAllowed {actions:?} · {:?} → {:?}\n{trials} trials and {steps} steps available · reserve up to {planned} steps, {milliseconds} ms, {mb} MiB",
            short(experiment.id()?),
            self.draft.outcome.ok_or("No goal")?,
            self.draft.methods,
            self.draft.products
        ))
    }

    fn replace(&mut self, subject: Subject, draft: Draft) -> Result<String, String> {
        self.set_draft(subject, draft, false)
    }

    fn set_draft(
        &mut self,
        subject: Subject,
        draft: Draft,
        continuation: bool,
    ) -> Result<String, String> {
        let next = subject.resolve(draft.clone())?;
        let revision = self.edit_revision.checked_add(1).ok_or("Draft revision exhausted")?;
        if let Some(session) = &mut self.session {
            if continuation {
                session.continue_with(next)?;
            } else {
                session.revise(next)?;
            }
        } else {
            self.session = Some(Session::new(next)?);
        }
        if let Subject::Lesson(lesson) = &subject {
            self.lesson = lesson.clone();
        }
        self.subject = subject;
        self.draft = draft;
        self.edit_revision = revision;
        self.result = None;
        self.review_pairs = None;
        self.evidence = None;
        self.inventory = None;
        self.fork = None;
        self.paused = false;
        self.index = 0;
        self.condition = None;
        self.preview()
    }

    fn select(&mut self, s: Subject) -> Result<String, String> {
        let draft = s.draft();
        self.replace(s, draft)
    }

    fn suggest(
        &self,
        person: &str,
        thread: &str,
        brief: &str,
        stop: &Stop,
    ) -> Result<String, String> {
        if brief.trim().is_empty() || brief.len() > 2048 {
            return Err("Enter a short goal.".into());
        }
        let (handle, host) = self
            .backend
            .as_ref()
            .ok_or("No Fiote connection. Native studies are available.")?
            .provider()?;
        let choices = Choice::MENU.iter().map(|(_, c)| *c).collect::<Vec<_>>();
        let prompt = format!(
            r#"Return only one editable experiment as JSON of the form {{"study":"wind","torque_only":true}}. For wind you can add "edits":[{{"search_with":["tune"]}},{{"deliver":["karma"]}}]. Choose one of direct, tune for controller gains, or search for designs and gains. Outputs can include comparison, design, binding and karma. Torque alone cannot change the design. Available study names {}. Use clock for a working clock, wind for keeping the bob stationary, hillside for a passive redesign of a site and construction for sequential work. For an ambiguous steady clock return {{"ambiguous":true}}. Never invent object identities, budgets, tools or execution. The person's brief is {}"#,
            serde_json::json!(choices),
            serde_json::json!(brief)
        );
        let prompt = format!(
            r#"For the hillside sample, optional "plots":{{"bounds":"0 0 20 14","sun":"3"}} limits the 4 m square house pads by west, south, east and north in whole metres and sets the minimum garden sun hours. {prompt}"#
        );
        let mut cancelled = stop.provider.subscribe();
        handle.block_on(async {
            tokio::select! {
                biased;
                _ = cancelled.wait_for(|value| *value) => Err("Fiote request cancelled".into()),
                reply = async {
                    let model = host.workspace_model(thread.trim()).await?;
                    let answer = host.workspace_reply_checked(&model, &prompt, &[], None, || async {
                        host.workspace_delegator(person.trim(), &model).await?;
                        if stop.cancel.is_cancelled() { return Err("Request withdrawn".into()); }
                        Ok(())
                    }).await?;
                    host.workspace_current(&model).await?;
                    host.workspace_delegator(person.trim(), &model).await?;
                    Ok(answer)
                } => reply,
            }
        })
    }

    fn receive_suggestion(&mut self, revision:u64, text:&str, stop:&Stop) -> Result<String,String> {
        let withdrawn = || stop.cancel.is_cancelled() || *stop.provider.borrow();
        if revision != self.edit_revision || withdrawn() {
            return Err("Draft withdrawn or superseded".into());
        }
        if text.len()>8192 {
            return Err("Draft too large.".into());
        }
        if serde_json::from_str::<serde_json::Value>(text)
            .is_ok_and(|v| v["ambiguous"] == true)
        {
            return Err("Choose Working clock for timekeeping or Wind to steady the bob.".into());
        }
        let (subject,mut draft) = patch(text)?;
        draft.budget = draft.budget.intersection(self.draft.budget);
        if let Freedom::Only(original) = &self.draft.freedom {
            let next = subject.offer()?;
            let selected = match &draft.freedom {
                Freedom::AllOffered => &next.actions,
                Freedom::Only(list) => list,
            };
            draft.freedom = Freedom::Only(original.intersection(selected).cloned().collect());
        }
        if withdrawn() {
            return Err("Draft withdrawn".into());
        }
        self.replace(subject,draft)
    }

    fn result(&self) -> Result<&Capture, String> {
        self.result
            .as_ref()
            .ok_or_else(|| "Run or reopen a trial first.".into())
    }

    fn run(&mut self, stop: &Stop) -> Result<String, String> {
        if self.paused {
            return Err("Resume or discard the paused trial.".into());
        }
        let task = self.subject.resolve(self.draft.clone())?;
        if self.session.is_none() {
            self.session = Some(Session::new(task)?);
        }
        let parent = Branch::open(&self.dir)?.head()?;
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let launcher = super::launcher(temp.path())?;
        let capture = worker::dispatch(
            &launcher,
            self.session.as_mut().ok_or("No experiment")?,
            self.subject.clone(),
            self.draft.clone(),
            &stop.cancel,
        )?;
        if stop.cancel.is_cancelled() {
            return Err("Trial withdrawn".into());
        }
        if self.matrix.implementation_revision != utils::build_info::revision()
            || self.matrix.trials.len() >= 64
        {
            let mut next = Matrix::new(utils::build_info::revision());
            next.record(&capture)?;
            self.matrix = next;
        } else {
            self.matrix.record(&capture)?;
        }
        self.index = capture.initial_selection();
        self.condition = None;
        self.parent = parent;
        self.review_pairs = None;
        self.evidence = None;
        self.inventory = None;
        self.result = Some(capture);
        self.review()
    }

    fn review(&self) -> Result<String, String> {
        let capture = self.result()?;
        let report = &capture.report;
        let status = if !report.feasible {
            "Goal unmet or unresolved"
        } else if capture.alternatives() > 1 {
            "Comparison includes a feasible result"
        } else {
            "Feasible"
        };
        let detail = match &report.evidence {
            Evidence::Room(c) => {
                let visit = &c.actual.visit;
                let first = visit.log.iter().find(|r| r.accepted && r.applied.is_some());
                let cause = first
                    .map(|r| {
                        format!(
                            "{} ns · {:?} → {:?} · {:.5} J",
                            r.at_ns, r.decision, r.applied, r.work_j
                        )
                    })
                    .unwrap_or_else(|| "No applied action".into());
                let tracking = c
                    .targets
                    .iter()
                    .max_by_key(|check| match check.verdict {
                        goals::Verdict::Unresolved => 2,
                        goals::Verdict::Fail => 1,
                        goals::Verdict::Pass => 0,
                    })
                    .map(|check| {
                        let error = check.worst.map_or_else(
                            || "unknown error".to_owned(),
                            |v| format!("{:.3}° error", v.to_degrees()),
                        );
                        format!(
                            "\n{} · {:?} · {error} at {:.3} s",
                            check.name,
                            check.verdict,
                            check.at_ns as f64 / 1e9
                        )
                    })
                    .unwrap_or_default();
                let edges=visit.override_edges.iter().take(8)
                    .map(|(at,high)|format!("{}{:.0}",if *high {"↑"} else {"↓"},*at as f64/1e6))
                    .collect::<Vec<_>>().join(" ");
                let rises=visit.driver_rises_ns.iter().take(8)
                    .map(|at|format!("{:.0}",*at as f64/1e6)).collect::<Vec<_>>().join(" ");
                format!(
                    "{cause}{tracking}\nFirst difference {:?} ns · replay {} · checkpoint {}\nLeft {:.4} rad · ordinary {:.4} rad\nOverride edges in ms ({}) {edges}\nDelivered rises in ms ({}) {rises}",
                    c.difference_ns,
                    c.replay_equal,
                    c.checkpoint_equal,
                    c.actual.left.angle,
                    c.ordinary.left.angle,
                    visit.override_edges.len(),visit.driver_rises_ns.len()
                )
            }
            Evidence::Wind(w) => w
                .candidates
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let (position, gust) = self.condition.and_then(Condition::gust)
                        .unwrap_or((0, wind::Gust::Reference));
                    let Some(m) = c.results.get(position) else {
                        return "Missing gust trace".to_owned();
                    };
                    format!(
                        "{} {:?} · {gust:?} · {} fits · {:.3}° · {:.3} rad/s · {:.4} J · {} interventions · {:.1} kg · {}",
                        if i == self.index { "→" } else { " " },
                        c.mode,
                        c.evaluated,
                        m.angle_rad.to_degrees(),
                        m.rate_rad_s,
                        m.work_j,
                        m.interventions,
                        c.design.model.mass_kg,
                        if w.frontier.contains(&i) {
                            "frontier".to_owned()
                        } else if c.score.feasible() {
                            "feasible".to_owned()
                        } else if let Some(failure) = c
                            .score
                            .checks
                            .iter()
                            .find(|x| x.verdict != goals::Verdict::Pass)
                        {
                            format!(
                                "{} {:?} at {:.3} s · {}",
                                failure.name,
                                failure.verdict,
                                failure.at_ns as f64 / 1e9,
                                failure.source
                            )
                        } else {
                            "unresolved".to_owned()
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Evidence::Site(s) => {
                if let Some(p) = s.alternatives.get(self.index) {
                    let beam = p.members.first().ok_or("The selected design has no beam")?;
                    format!(
                        "{} of {} · {} · {} s · {:.0} kg m\nGarden {:.2} h · cut {:.2} m³ · {} steps\n{} · T{:02} → {} mm · offcut {} mm",
                        self.index + 1,
                        s.alternatives.len(),
                        p.name,
                        p.duration_s,
                        p.haul_kg_m,
                        p.garden_hours,
                        p.cut_m3,
                        p.steps.len(),
                        beam.name,
                        beam.tree,
                        beam.length_mm,
                        beam.offcut_mm
                    )
                } else {
                    format!("Rejected · {:?}", s.rejected.first())
                }
            }
            Evidence::Learning(r) => {
                let mut detail = format!(
                    "Deployment {} bytes · checkpoint {} bytes",
                    r.artifact.as_ref().map_or(0, Vec::len),
                    r.checkpoint.as_ref().map_or(0, Vec::len)
                );
                if let Some(rule) = r.evidence.get("rule") {
                    detail.push_str(&format!(
                        "\nKarma · stiffness {} N·m/rad · damping {} N·m·s/rad · reads wind {}",
                        rule["k_nm_per_rad"], rule["c_nm_s_per_rad"], rule["reads_wind_nm"]
                    ));
                }
                if let Some(history) = r.evidence.get("block_cost") {
                    detail.push_str(&format!("\n{} epochs completed · {} remaining · {} steps repeated to restore the batch",
                        history["completed_epochs"],history["epochs_remaining"],history["regenerated_steps"]));
                }
                if let Some(tests) = r
                    .evidence
                    .get("reference_reversed_shifted")
                    .and_then(|v| v.as_array())
                {
                    for (name, sample) in ["Reference", "Reversed", "Shifted"].iter().zip(tests) {
                        detail
                            .push_str(&format!("\n{name} gust · feasible {}", sample["feasible"]));
                    }
                }
                detail
            }
            Evidence::Chair(c) => c
                .branches
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let (floor, hard) = self.condition.and_then(Condition::push)
                        .unwrap_or((Floor::Tile, false));
                    let Some((trial, _)) = b.playback(floor, hard) else {
                        return "Missing push trace".to_owned();
                    };
                    let score = trial.assisted;
                    let outcome = if !trial.resolved { "unresolved" }
                        else if score.stable() { "stable" } else { "limit exceeded" };
                    format!(
                        "{} {:?} · {:.0} cm stance · {floor:?} {:.0} N · {outcome} · {:.2}° · {:.1} mm slip\n   {} passed · {} without assistance · {} held out",
                        if i == self.index { "→" } else { " " },
                        b.response,
                        b.design.half_spread_m * 200.,
                        trial.push.force_n,
                        score.max_tilt_deg,
                        score.max_slip_m * 1000.,
                        b.passes,
                        b.passes_after_withdrawal,
                        b.held_out_passes
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Evidence::Bridge(b) => {
                let stream = b.inspection_stream();
                let source = if b.stream.is_some() {
                    "Saved fixture"
                } else {
                    "Reconstructed reference for an older trial"
                };
                let mut detail = format!(
                    "{source} · {} stones · {} m channel · {} m water depth · {} kg cart at {} m/s",
                    stream.stones.len(), stream.width_m, stream.water_depth_m,
                    stream.cart_kg, stream.speed_m_s
                );
                for (i, t) in b.trials.iter().enumerate() {
                    let a = &t.arrangement;
                    detail.push_str(&format!(
                        "\n{} {:?} · centered {:?} · offset {:?} · released {:?} · {:.2} m³/s\n  {:.2} s planning · {:.1} J · {} messages · {} lost · {} collisions · {} unresolved",
                        if i == self.index { "→" } else { " " },
                        a.policy, t.centered.outcome, t.offset.outcome, t.released.outcome,
                        t.centered.discharge_m3_s, a.planning_s, a.work_j, a.messages,
                        a.lost, a.collisions, a.unresolved
                    ));
                }
                detail
            }
            Evidence::Tank(t) => t
                .iter()
                .map(|r| {
                    format!(
                        "{:?} · rain {} L · at 60 s {} L · {:?} · final {} L · cost {} · met {}",
                        r.policy, r.rain_l, r.at_60_l, r.decisions[1], r.at_90_l, r.cost, r.feasible
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Evidence::Clock(c) => format!(
                "Baseline {:.4} s · peak frame angle {:.3}°",
                c.period_s,
                c.frame_peak_rad.to_degrees()
            ),
            Evidence::Engineering(e) => {
                let joint=e.fit.as_ref().map_or_else(||"No fastener fit supplied".to_owned(),|fit|
                    format!("Bolt {} · face {} · washers {:.2} mm · sweep gap {:.2} mm at {:.1}°\nAssumed clamp {:.1} N · slip margin {:.1} N · holds {}",
                        fit.occurrence,fit.face,fit.stack_mm,fit.folding_clearance_mm,
                        fit.closest_angle_rad.to_degrees(),fit.joint.assumed_preload_n,
                        fit.slip_margin_n,fit.holds_under_assumptions));
                let die=e.operating_point.as_ref().map_or_else(
                    ||"No process deck supplied. Sheet estimate only.".to_owned(),
                    |p|format!("{} · {:.1} K · {:.3} Ω · {:.2} aF · {:.4} V DC\nResistance and capacitance references {}",
                        p.probe.process.name,p.probe.process.temperature_k,p.response.series_ohm,
                        p.response.shunt_f*1e18,p.response.dc_out_v,
                        if p.verified() {"matched"} else {"missing or outside tolerance"}));
                let loads=e.shoulder_load.iter().map(|load|
                    format!("{:.1} kg requires {:.2} N·m · limit {:.2} N·m · feasible {}",
                        load.payload_kg,load.required_nm,load.limit_nm,load.feasible))
                    .collect::<Vec<_>>().join("\n");
                let limits = e
                    .capabilities
                    .iter()
                    .map(|c| format!("{} · {:?} · {}", c.subject, c.fidelity, c.limit))
                    .collect::<Vec<_>>()
                    .join("\n");
                format!(
                    "Jaw {:.2} mm\n{loads}\n{joint}\nBoard movement {:.3} mm · copper {:.6} → {:.6} Ω\nNominal sheet {:.3} Ω + contacts {:.3} Ω · {} cells · {:.4} mA at 1 V\n{die}\n{limits}",
                    e.jaw_m * 1000.,
                    (e.board.x_nm as f64-e.board.original_x_nm as f64)*1e-6,
                    e.board.before_ohm,e.board.after_ohm,
                    e.extraction.sheet_ohm,
                    e.extraction.contacts_ohm,
                    e.extraction.cells,
                    e.extraction.current_at_one_volt_a * 1000.
                )
            }
            Evidence::Household(h) => {
                let p = &h.site.alternatives[h.index];
                format!(
                    "{} · {:.1} hours of garden sun · {} lots posted\n{}\nVisit · first difference {:?} ns · replay {}",
                    p.name,
                    p.garden_hours,
                    h.ledger.postings().len(),
                    h.chair.summary,
                    h.visit.difference_ns,
                    h.visit.replay_equal
                )
            }
            Evidence::Area(a) => {
                let field=a.field.as_ref().map_or_else(String::new,|f|format!(
                    "\nMoving sensor {:.2} → {:.2} → {:.2} N\nOpposing fields {:.2} N · stronger pair {:.2} → {:.2} N after cap\nConservative drag {:.2} N · reaction {:.2} N · open system {:.3} N·s",
                    f.sensor_n[0][1],f.sensor_n[1][1],f.sensor_n[2][1],
                    f.sum_n[1],f.saturation_before_n[1],f.saturation_after_n[1],
                    f.drag_n,a.drag_reaction_n,f.injected_ns));
                format!("Listed {:?} · inside {:?} · both {:?} · either {:?}\nFirst visitor {} · stale reply refused {} · force after release {:.2} N{field}\nBuoyancy {:.3} → {:.3} N · separate transfer {:.3} kg",
                    a.members[0],a.members[1],a.members[2],a.members[3],a.first_visitor,
                    a.delayed_reply_refused,a.released_force_n,a.buoyancy_n[0],a.buoyancy_n[1],a.transferred_kg)
            }
        };
        Ok(format!(
            "{} · {status}\n{} steps · {} ms · {} g drawn · {} · trial {}\n{detail}",
            report.summary,
            report.steps,
            capture.elapsed_ms,
            report.material_g,
            capture.enforcement,
            report.ticket.trial
        ))
    }

    fn keep(&mut self, stop: &Stop) -> Result<String, String> {
        let c = self.result()?;
        if self.subject.resolve(self.draft.clone())?.id()? != c.input.ticket.task {
            return Err("The active draft no longer permits this trial".into());
        }
        let actor = digest(LOCAL);
        let matrix = self.matrix.bytes()?;
        let votes = self
            .review_pairs
            .as_ref()
            .map(Review::records)
            .transpose()?;
        let transaction = digest(
            &serde_json::to_vec(&(
                archive::transaction(actor, self.parent, c, self.index)?,
                digest(&matrix),
                votes.as_deref().map(digest),
            ))
            .map_err(|e| e.to_string())?,
        );
        let mut p = c.prepare(
            &self.subject,
            Selection {
                parent: self.parent,
                actor,
                transaction,
                index: self.index,
            },
        )?;
        p.products.insert(Product::Matrix, matrix);
        if let Some(bytes) = votes {
            p.products.insert(Product::Feedback, bytes);
        }
        let summary = c.report.summary.clone();
        let mut b = Branch::open(&self.dir)?;
        if let Some(base) = self.parent
            && b.head()? == Some(base)
        {
            let old = b.manifest(base)?;
            if old.actor == actor
                && old.source == p.source
                && old.reservations == p.reservations
                && old.products.len() == p.products.len()
                && p.products
                    .iter()
                    .all(|(k, v)| old.products.get(k) == Some(&digest(v)))
            {
                archive::revalidate(&old, &self.subject)?;
                return Ok(format!("Kept {} · unchanged", short(base)));
            }
        }
        let root = b.publish(&p, |m| {
            if stop.cancel.is_cancelled() {
                return Err("Adoption cancelled".into());
            }
            if m.actor != actor {
                return Err("Wrong owner".into());
            }
            archive::revalidate(m, &self.subject)
        })?;
        self.parent = Some(root);
        Ok(format!(
            "Kept {} · {} products · {}",
            short(root),
            p.products.len(),
            summary
        ))
    }

    fn open(&mut self) -> Result<String, String> {
        let (root, capture, index, matrix, votes) = {
            let b = Branch::open(&self.dir)?;
            let root = b.head()?.ok_or("No kept result")?;
            let manifest = b.manifest(root)?;
            if manifest.actor != digest(LOCAL) {
                return Err("Different owner".into());
            }
            if manifest.products.contains_key(&Product::Empty) {
                return Err("No kept result".into());
            }
            let capture = archive::reopen(&b, root)?;
            let index: usize = serde_json::from_slice(&b.product(root, Product::Selection)?)
                .map_err(|e| e.to_string())?;
            let matrix = Matrix::reopen(&b.product(root, Product::Matrix)?)?;
            matrix.validate_latest(&capture)?;
            let votes = if manifest.products.contains_key(&Product::Feedback) {
                let Evidence::Wind(w) = &capture.report.evidence else {
                    return Err("No paired motions".into());
                };
                Some(Review::reopen(
                    w,
                    capture.input.draft.seed,
                    &b.product(root, Product::Feedback)?,
                )?)
            } else {
                None
            };
            (root, capture, index, matrix, votes)
        };
        self.replace(capture.input.subject.clone(), capture.input.draft.clone())?;
        self.matrix = matrix;
        self.review_pairs = votes;
        self.index = index;
        self.parent = Some(root);
        self.result = Some(capture);
        Ok(format!("Reopened {}\n{}", short(root), self.review()?))
    }

    pub fn act(&mut self, action: Action, stop: &Stop) -> Result<String, String> {
        if stop.cancel.is_cancelled() {
            return Err("Cancelled".into());
        }
        if self.review_pairs.as_ref().is_some_and(Review::pending)
            && matches!(
                &action,
                Action::Evidence
                    | Action::ShowCondition(_)
                    | Action::Matrix
                    | Action::Next
                    | Action::Keep
                    | Action::Replay
                    | Action::Public
            )
        {
            return Err("Finish the blind comparison first. Choose Unsure to abstain.".into());
        }
        self.controls_visible = matches!(&action, Action::Control(_));
        match action {
            Action::Control(edit) => {
                self.workshop
                    .act(edit, &self.dir, self.backend.as_ref(), stop)
            }
            Action::Select(c) => self.select(c.subject()),
            Action::RunStudy(c) => {
                self.select(c.subject())?;
                self.run(stop)
            }
            Action::ShowCondition(condition) => {
                let evidence = &self.result()?.report.evidence;
                if condition.gust().is_some() && !matches!(evidence, Evidence::Wind(_)) {
                    return Err("Run Compare gusts first.".into());
                }
                if condition.push().is_some() && !matches!(evidence, Evidence::Chair(_)) {
                    return Err("Run Push chair first.".into());
                }
                self.condition = Some(condition);
                self.review()
            }
            Action::ResetHand(value) => {
                let target_degrees = value
                    .trim()
                    .parse::<u8>()
                    .map_err(|_| "Use 10, 20 or 30 degrees")?;
                if !matches!(target_degrees, 10 | 20 | 30) {
                    return Err("Use 10, 20 or 30 degrees".into());
                }
                self.lesson = Lesson::default();
                self.lesson.target_degrees = target_degrees;
                Ok(self.lesson.summary())
            }
            Action::Hand { sign, periods } => {
                if self.paused {
                    return Err("Resume before recording".into());
                }
                self.lesson.press(
                    sign,
                    periods
                        .trim()
                        .parse()
                        .map_err(|_| "Enter the number of 20 ms intervals")?,
                )
            }
            Action::Rewind(periods) => self.lesson.rewind(
                periods
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a rewind length")?,
            ),
            Action::Recover(position) => {
                let capture = self.result()?;
                let (Subject::Lesson(original), Evidence::Learning(report)) =
                    (&capture.input.subject, &capture.report.evidence)
                else {
                    return Err("Run the recorded lesson first".into());
                };
                let mut lesson = original.clone();
                let message = lesson.recover(
                    report,
                    position
                        .trim()
                        .parse()
                        .map_err(|_| "Enter a decision position")?,
                )?;
                self.lesson = lesson;
                Ok(message)
            }
            Action::UseHand => self.select(Subject::Lesson(self.lesson.clone())),
            Action::Inventory(text) => {
                let query = text.trim().to_lowercase();
                let page = self
                    .inventory
                    .as_ref()
                    .filter(|(k, _)| k == &query)
                    .map_or(0, |(_, n)| *n);
                let (message, next) =
                    super::inventory::inspect(self.result()?, self.index, &query, page)?;
                self.inventory = Some((query, next));
                Ok(message)
            }
            Action::SetLimits {
                trials,
                steps,
                wall,
            } => {
                let mut draft = self.draft.clone();
                draft.budget.trials = trials
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a whole number of trials")?;
                draft.budget.steps = steps
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a whole number of steps")?;
                draft.budget.wall_ms = wall.trim().parse().map_err(|_| "Enter milliseconds")?;
                self.replace(self.subject.clone(), draft)
            }
            Action::TuneRule {
                stiffness,
                damping,
                sense_wind,
            } => self.select(Subject::Rule {
                stiffness: stiffness
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a stiffness from 0 to 20")?,
                damping: damping
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a damping gain from 0 to 20")?,
                sense_wind,
            }),
            Action::Source(text) => self
                .select(serde_json::from_str(&text).map_err(|e| format!("Invalid subject · {e}"))?),
            Action::Edit(edit) => {
                let mut draft = self.draft.clone();
                draft.edit(edit);
                self.replace(self.subject.clone(), draft)
            }
            Action::Ramp {
                start,
                end,
                tolerance,
            } => {
                let Subject::Room { plan, .. } = &self.subject else {
                    return Err("Choose a room to set an angle target".into());
                };
                let radians = |v: String| {
                    v.trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|x| x.is_finite() && x.abs() <= 360.)
                        .map(f64::to_radians)
                        .ok_or("Use angles between −360° and 360°")
                };
                let target = goals::Target {
                    role: "room".into(),
                    frame: goals::Frame::Gravity,
                    unit: goals::Unit::Radian,
                    from_ns: 0,
                    through_ns: plan.end_ns,
                    tolerance: radians(tolerance)?,
                    knots: vec![(0, radians(start)?), (plan.end_ns, radians(end)?)],
                };
                let mut draft = self.draft.clone();
                draft.edit(goals::Edit::Targets(vec![target]));
                self.replace(self.subject.clone(), draft)
            }
            Action::Patch(text) => {
                let (subject, draft) = patch(&text)?;
                self.replace(subject, draft)
            }
            Action::Fiote {
                person,
                thread,
                brief,
            } => {
                let revision = self.edit_revision;
                let text = self.suggest(&person, &thread, &brief, stop)?;
                self.receive_suggestion(revision,&text,stop)
            }
            Action::Restrict | Action::All => {
                let mut draft = self.draft.clone();
                if matches!(action, Action::Restrict) {
                    narrow(&self.subject, &mut draft)?;
                } else {
                    draft.freedom = Freedom::AllOffered;
                }
                self.replace(self.subject.clone(), draft)
            }
            Action::Observe => {
                let Subject::Room { plan, .. } = &self.subject else {
                    return Err("Choose a room first".into());
                };
                let observation=Subject::Room {
                    plan: plan.clone(),
                    will: Will::Ordinary,
                };
                let mut draft=observation.draft();
                draft.targets=self.draft.targets.clone();
                draft.budget=self.draft.budget;
                draft.freedom=Freedom::Only(Default::default());
                self.set_draft(observation,draft,true)
            }
            Action::MissingTree => {
                let Subject::Site(mut study) = self.subject.clone() else {
                    return Err("Choose a hillside first".into());
                };
                let t = study.trees.iter_mut().find(|t| t.id == 4).ok_or("No T04")?;
                t.present = false;
                t.revision = t.revision.checked_add(1).ok_or("Revision exhausted")?;
                let impact = self.result.as_ref().and_then(|c| match &c.report.evidence {
                    Evidence::Site(report) => {
                        report.alternatives.get(self.index).map(|p| p.impact(4))
                    }
                    _ => None,
                });
                let mut text = self.select(Subject::Site(study))?;
                if let Some(i) = impact {
                    text.push_str(&format!("\nT04 removed · {} steps and {} lots affected · {} independent steps to reschedule",
                        i.invalid_steps.len(), i.derived_lots.len(), i.independent_steps.len()));
                }
                Ok(text)
            }
            Action::Epoch => {
                let study = match self.result.as_ref().map(|c| &c.report.evidence) {
                    Some(Evidence::Learning(r))
                        if r.checkpoint.is_some() && r.artifact.is_none() =>
                    {
                        Study::Resume {
                            checkpoint: r.checkpoint.clone().ok_or("no checkpoint")?,
                        }
                    }
                    _ => match &self.subject {
                        Subject::Learn(s) | Subject::Epoch(s) => s.clone(),
                        _ => return Err("Choose Train swing or Reinforce first.".into()),
                    },
                };
                if self.paused {
                    return Err("Resume before starting another epoch".into());
                }
                let next = Subject::Epoch(study);
                let mut draft = next.draft();
                draft.budget = self.draft.budget;
                draft.freedom = self.draft.freedom.clone();
                self.set_draft(next, draft, true)?;
                self.run(stop)
            }
            Action::Run => self.run(stop),
            Action::Preview => self.preview(),
            Action::Fork => {
                if self.paused {
                    return Err("Resume before advancing another fork".into());
                }
                let Subject::Room { will, plan } = &self.subject else {
                    return Err("Choose a room first".into());
                };
                let mut trial = VisitTrial::with_plan(*will, plan.clone())?;
                trial.advance_to(3_150_000_000)?;
                self.fork = Some(trial.save()?);
                self.paused = true;
                Ok(format!(
                    "Paused at 3.15 s · {} edges · light {}",
                    trial.trace().override_edges.len(),
                    trial.sample().delivered
                ))
            }
            Action::Pause => {
                self.paused = true;
                if let Some(s) = &mut self.session {
                    s.pause();
                }
                if self.result.is_some() {
                    Ok(format!("Paused · result retained\n{}", self.review()?))
                } else {
                    Ok("Paused · no new trial or simulation step".into())
                }
            }
            Action::Release | Action::Resume => {
                if let Some(s) = &mut self.session {
                    s.resume(&self.subject.offer()?)?;
                }
                self.paused = false;
                if let Some(bytes) = self.fork.take() {
                    let mut trial = VisitTrial::reopen(&bytes)?;
                    if matches!(action, Action::Release) {
                        trial.release();
                    }
                    let r = trial.finish()?;
                    return Ok(format!(
                        "Fork complete · {} driver edges · left {:.5} rad",
                        r.visit.override_edges.len(),
                        r.left.angle
                    ));
                }
                if matches!(action, Action::Release) {
                    if let Some(s) = &mut self.session {
                        s.cancel();
                    }
                    return Ok("Released · retained results and kept designs remain".into());
                }
                self.preview()
            }
            Action::Discard => {
                self.edit_revision=self.edit_revision.checked_add(1).ok_or("Draft revision exhausted")?;
                if let Some(s) = &mut self.session {
                    s.cancel();
                }
                self.session = None;
                self.lesson = Lesson::default();
                self.matrix = Matrix::new(utils::build_info::revision());
                self.fork = None;
                self.result = None;
                self.review_pairs = None;
                self.evidence = None;
                self.inventory = None;
                self.paused = false;
                Ok("Discarded private trial".into())
            }
            Action::Next => {
                let n = self.result()?.alternatives();
                self.inventory = None;
                self.index = (self.index + 1) % n.max(1);
                self.review()
            }
            Action::Keep => self.keep(stop),
            Action::Reopen => self.open(),
            Action::Undo => {
                let mut branch = Branch::open(&self.dir)?;
                let head = branch.head()?.ok_or("No kept result")?;
                let actor = digest(LOCAL);
                if self.parent != Some(head) {
                    return Err("Reopen the current result before undoing it".into());
                }
                if branch.manifest(head)?.actor != actor {
                    return Err("Different owner".into());
                }
                let root = branch.restore(
                    head,
                    actor,
                    digest(&lince_scene::Pid::generate().0.to_le_bytes()),
                    |_| {
                        if stop.cancel.is_cancelled() {
                            Err("Cancelled".into())
                        } else {
                            Ok(())
                        }
                    },
                )?;
                self.parent = Some(root);
                Ok(format!(
                    "Restored previous bundle · {} · Reopen to inspect",
                    short(root)
                ))
            }
            Action::Replay => {
                let old = self.result.as_ref().ok_or("Run or reopen a trial first.")?;
                let session = self.session.as_mut().ok_or("No experiment")?;
                let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
                let launcher = super::launcher(scratch.path())?;
                let evidence = old.replay_with_worker(&launcher, session, &stop.cancel)?;
                let mode = match &old.report.evidence {
                    Evidence::Room(_) | Evidence::Household(_) => "restored visit",
                    _ => "pinned input",
                };
                Ok(format!(
                    "Replayed offline · {mode} · evidence {}",
                    short(evidence)
                ))
            }
            Action::Redeploy | Action::Continue => {
                let branch = Branch::open(&self.dir)?;
                let root = branch.head()?.ok_or("Keep a model or checkpoint first")?;
                if branch.manifest(root)?.actor != digest(LOCAL) {
                    return Err("Different owner".into());
                }
                let capture = archive::reopen(&branch, root)?;
                let next = if matches!(action, Action::Continue) {
                    Subject::Learn(Study::Resume {
                        checkpoint: branch.product(root, Product::State)?,
                    })
                } else if let Evidence::Wind(c) = &capture.report.evidence {
                    let index: usize =
                        serde_json::from_slice(&branch.product(root, Product::Selection)?)
                            .map_err(|e| e.to_string())?;
                    let chosen = c.candidates.get(index).ok_or("Missing stored pair")?;
                    if !chosen.mode.controlled() {
                        return Err("This design has no active controller".into());
                    }
                    Subject::WindTrial(wind::Proposal {
                        mode: chosen.mode,
                        design: chosen.design,
                        gains: chosen.gains,
                        change_ns: chosen
                            .results
                            .first()
                            .ok_or("Missing reference trial")?
                            .swap_ns,
                    })
                } else {
                    Subject::Learn(Study::Replay {
                        artifact: branch.product(root, Product::Policy)?,
                        target_degrees: 20,
                    })
                };
                drop(branch);
                self.select(next)
            }
            Action::Compare => {
                if self.review_pairs.is_none() {
                    let capture = self.result()?;
                    let Evidence::Wind(c) = &capture.report.evidence else {
                        return Err("Run Wind before comparing motions".into());
                    };
                    self.review_pairs = Some(Review::new(c, capture.input.draft.seed)?);
                }
                self.review_pairs.as_mut().ok_or("No comparison")?.present()
            }
            Action::Vote(preference) => {
                let (message, selected) = self
                    .review_pairs
                    .as_mut()
                    .ok_or("Compare motion before voting")?
                    .vote(preference)?;
                if let Some(i) = selected {
                    self.index = i;
                }
                Ok(message)
            }
            Action::Matrix => {
                let mut message = self.matrix.summary();
                for stage in &self.matrix.coverage {
                    message.push_str(&format!(
                        "\n{:02} · {} · {} passed · {} failed · {} open",
                        stage.stage,
                        stage.proposed,
                        stage.passing_measurements,
                        stage.failing_measurements,
                        stage.unmeasured
                    ));
                }
                Ok(message)
            }
            Action::Evidence => {
                if self.evidence.is_none() {
                    let text = serde_json::to_string(&self.result()?.report.evidence)
                        .map_err(|e| e.to_string())?;
                    let hash = digest(text.as_bytes());
                    self.evidence = Some((text, 0, hash));
                }
                let (text, offset, hash) = self.evidence.as_mut().ok_or("No evidence")?;
                let start = *offset;
                let mut end = (start + 3072).min(text.len());
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                *offset = if end == text.len() { 0 } else { end };
                Ok(format!(
                    "Evidence {} · bytes {}–{} of {} · Show evidence advances
{}",
                    short(*hash),
                    start + 1,
                    end,
                    text.len(),
                    &text[start..end]
                ))
            }
            Action::Public => {
                String::from_utf8(archive::public_view(self.result()?)?).map_err(|e| e.to_string())
            }
            Action::Trace => {
                let p = match &self.result()?.report.evidence {
                    Evidence::Site(s) => s.alternatives.get(self.index),
                    Evidence::Household(h) => h.site.alternatives.get(h.index),
                    _ => return Err("Run a site study first".into()),
                }
                .ok_or("No complete design")?;
                let m = p.members.first().ok_or("No beam")?;
                Ok(format!(
                    "{} · lot {} · {} mm · T{:02} · origins {:?}\n{} mm offcut · {} g kerf · {} g trim\nDependent elements · {}",
                    m.name,
                    m.lot,
                    m.length_mm,
                    m.tree,
                    p.ledger.origins(m.lot),
                    m.offcut_mm,
                    m.kerf_g,
                    m.trim_g,
                    p.affected_by(m.tree).join(", ")
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn stop() -> Stop {
        Stop {
            cancel: Arc::new(lince_worker::Cancel::new().unwrap()),
            provider: tokio::sync::watch::channel(false).0,
            progress: None,
        }
    }

    #[test]
    fn scripted_and_native_entry_share_the_same_resolver_and_grant() {
        for &(_, choice) in Choice::MENU {
            let direct = choice.subject();
            let text = serde_json::json!({"study":choice}).to_string();
            let (scripted, draft) = patch(&text).unwrap();
            assert_eq!(
                direct.resolve(direct.draft()).unwrap().id().unwrap(),
                scripted.resolve(draft).unwrap().id().unwrap()
            );
        }
        let subject = Choice::Wind.subject();
        let mut draft = subject.draft();
        narrow(&subject, &mut draft).unwrap();
        let (scripted, edits) = patch(r#"{"study":"wind","torque_only":true}"#).unwrap();
        let task = subject.resolve(draft).unwrap();
        assert_eq!(
            task.id().unwrap(),
            scripted.resolve(edits).unwrap().id().unwrap()
        );
        for action in &task.offer().actions {
            assert_eq!(
                task.allowed(action, task.offer()),
                action.action == goals::Action::Torque
            );
        }
        for invalid in [
            r#"{"study":"wind","publish":true}"#,
            r#"{"study":"clock","torque_only":true}"#,
            r#"{"study":"wind","edits":[{"goal":"working_clock"}]}"#,
            r#"{"study":"wind","study":"clock"}"#,
            r#"{"ambiguous":true}"#,
        ] {
            assert!(patch(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn proposal_obeys_the_live_revision_cancellation_and_operator_grant() {
        let dir=tempfile::tempdir().unwrap();
        let mut studio=Studio::new(dir.path().join("branch"),None);
        let request=stop();
        studio.act(Action::Select(Choice::Wind),&request).unwrap();
        let first=studio.edit_revision;
        let original=studio.preview().unwrap();
        let absent=studio.act(Action::Fiote{
            person:"fixture".into(),thread:"fixture".into(),brief:"Adjust the swing".into(),
        },&request).unwrap_err();
        assert!(absent.contains("No Fiote connection"));
        let reply=r#"{"study":"wind","edits":[{"deliver":["design"]}]}"#;
        let cancelled=stop();
        cancelled.stop();
        assert!(studio.receive_suggestion(first,reply,&cancelled).is_err());
        let paused=stop();
        paused.provider.send_replace(true);
        assert!(studio.receive_suggestion(first,reply,&paused).is_err());
        assert_eq!(studio.preview().unwrap(),original);
        studio.act(Action::Restrict,&request).unwrap();
        let restricted=studio.preview().unwrap();
        assert!(studio.receive_suggestion(first,reply,&request).is_err());
        assert!(studio.receive_suggestion(studio.edit_revision,reply,&request).is_err());
        assert_eq!(studio.preview().unwrap(),restricted);
        studio.act(Action::All,&request).unwrap();
        assert_eq!(studio.preview().unwrap(),original);
        assert!(studio.receive_suggestion(first,reply,&request).is_err());
        studio.receive_suggestion(studio.edit_revision,
            r#"{"study":"wind","torque_only":true}"#,&request).unwrap();
        assert_eq!(studio.preview().unwrap(),restricted);
        assert!(!studio.dir.exists());
    }

    #[test]
    fn observing_the_same_room_keeps_targets_and_charges_prior_work() {
        let dir=tempfile::tempdir().unwrap();
        let mut studio=Studio::new(dir.path().join("branch"),None);
        let request=stop();
        studio.act(Action::Ramp{start:"0".into(),end:"5".into(),tolerance:"1".into()},&request).unwrap();
        studio.act(Action::SetLimits{
            trials:"3".into(),steps:"200000".into(),wall:"30000".into()
        },&request).unwrap();
        let targets=serde_json::to_value(&studio.draft.targets).unwrap();
        let session=studio.session.as_mut().unwrap();
        let cost=goals::Cost{steps:7,..Default::default()};
        let ticket=session.reserve(goals::Method::Direct,goals::Product::Binding,cost).unwrap();
        session.settle(ticket,Some(cost)).unwrap();
        let remaining=session.remaining();
        studio.act(Action::Observe,&request).unwrap();
        assert_eq!(remaining,studio.session.as_ref().unwrap().remaining());
        assert_eq!(remaining.trials,2);
        assert_eq!(serde_json::to_value(&studio.draft.targets).unwrap(),targets);
        assert!(matches!(&studio.draft.freedom,Freedom::Only(actions) if actions.is_empty()));
        assert!(studio.subject.offer().unwrap().actions.is_empty());
    }

    #[test]
    fn native_search_and_output_edits_resolve_like_a_provider_draft() {
        let dir = tempfile::tempdir().unwrap();
        let mut studio = Studio::new(dir.path().join("branch"), None);
        let request = stop();
        for action in [
            Action::Select(Choice::Wind),
            Action::Restrict,
            Action::Edit(goals::Edit::SearchWith([goals::Method::Tune].into())),
            Action::Edit(goals::Edit::Deliver([goals::Product::Karma].into())),
        ] {
            studio.act(action, &request).unwrap();
        }
        let (subject, draft) = patch(r#"{"study":"wind","torque_only":true,"edits":[{"search_with":["tune"]},{"deliver":["karma"]}]}"#).unwrap();
        assert_eq!(
            studio.session.as_ref().unwrap().task(),
            subject.resolve(draft).unwrap().id().unwrap()
        );
        let before = studio.preview().unwrap();
        assert!(
            studio
                .act(
                    Action::Edit(goals::Edit::Deliver([goals::Product::Design].into())),
                    &request
                )
                .is_err()
        );
        assert_eq!(before, studio.preview().unwrap());
        assert!(!studio.dir.exists());
    }

    #[test]
    fn admission_pause_and_a_retired_draft_never_publish() {
        let dir = tempfile::tempdir().unwrap();
        let mut studio = Studio::new(dir.path().join("branch"), None);
        let request = stop();
        studio.act(Action::Fork, &request).unwrap();
        assert!(studio.act(Action::Run, &request).is_err());
        assert!(
            studio
                .act(Action::Release, &request)
                .unwrap()
                .starts_with("Fork complete")
        );
        assert!(studio.fork.is_none());
        studio.act(Action::Select(Choice::Wind), &request).unwrap();
        let before = studio.preview().unwrap();
        let stale = stop();
        stale.stop();
        assert!(studio.act(Action::Select(Choice::Clock), &stale).is_err());
        assert!(
            studio
                .act(
                    Action::SetLimits {
                        trials: "0".into(),
                        steps: "1".into(),
                        wall: "1".into()
                    },
                    &request
                )
                .is_err()
        );
        assert_eq!(studio.preview().unwrap(), before);
        assert!(!studio.dir.exists());
    }

    #[test]
    fn redeploying_a_live_pair_retains_the_swap_and_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let mut studio = Studio::new(dir.path().to_owned(), None);
        let subject = Subject::WindTrial(wind::Proposal {
            mode: wind::Mode::Open,
            design: wind::Design {
                area_m2: 0.002,
                ..wind::Design::default()
            },
            gains: [5., 3.],
            change_ns: Some(4_000_000_000),
        });
        studio.select(subject.clone()).unwrap();
        let input = worker::InputData {
            subject: subject.clone(),
            draft: subject.draft(),
            ticket: goals::Ticket {
                task: studio.session.as_ref().unwrap().task(),
                epoch: 0,
                trial: 1,
            },
        };
        let report = worker::run(&input, || false).unwrap();
        let c = Capture {
            input,
            report,
            elapsed_ms: 1,
            enforcement: "fixture".into(),
        };
        studio.index = c.initial_selection();
        assert_eq!(studio.index, 1);
        studio.matrix.record(&c).unwrap();
        studio.result = Some(c);
        let request = stop();
        studio.act(Action::Keep, &request).unwrap();
        studio.act(Action::Redeploy, &request).unwrap();
        assert_eq!(
            studio.subject.offer().unwrap().base,
            subject.offer().unwrap().base
        );
    }

    #[test]
    fn blind_choice_survives_reopen_without_creating_an_extra_generation() {
        let dir = tempfile::tempdir().unwrap();
        let mut studio = Studio::new(dir.path().to_owned(), None);
        let s = Subject::Wind;
        let draft = s.draft();
        let ticket = goals::Ticket {
            task: s.resolve(draft.clone()).unwrap().id().unwrap(),
            epoch: 0,
            trial: 1,
        };
        studio.select(s.clone()).unwrap();
        let input = worker::InputData {
            subject: s,
            draft,
            ticket,
        };
        let report = worker::run(&input, || false).unwrap();
        let capture = Capture {
            input,
            report,
            elapsed_ms: 1,
            enforcement: "in-process fixture".into(),
        };
        studio.matrix.record(&capture).unwrap();
        let Evidence::Wind(w) = &capture.report.evidence else {
            panic!()
        };
        studio.index = w.frontier[0];
        studio.result = Some(capture);
        let token = stop();
        studio.act(Action::Compare, &token).unwrap();
        assert!(studio.timeline().is_none());
        studio.act(Action::Vote(Preference::Tie), &token).unwrap();
        studio.act(Action::Keep, &token).unwrap();
        let root = studio.parent.unwrap();
        let choice = studio.index;
        studio.act(Action::Discard, &token).unwrap();
        studio.act(Action::Reopen, &token).unwrap();
        assert_eq!(studio.index, choice);
        assert!(studio.review_pairs.is_some());
        assert!(
            studio
                .act(Action::Keep, &token)
                .unwrap()
                .contains("unchanged")
        );
        assert_eq!(studio.parent, Some(root));
        studio.act(Action::Undo, &token).unwrap();
        assert!(studio.act(Action::Reopen, &token).is_err());
    }
}
