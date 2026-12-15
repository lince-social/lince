//! Hand control on a training start. Only categorical decisions cross the
//! worker boundary. The worker reconstructs every observation from the solver.
//! A release ends the labelled clip. Its unforced continuation is still scored.
use super::network::{Adam, Network, Schema, distribution};
use super::swing::{self, Conditions, Episode, Frame, Observation, Pulse, Score, Split, Start};
use super::{Random, Report, package, training};
use crate::geist::runtime::{Motion, Pendulum};
use crate::geist::{Digest, digest};
use serde::{Deserialize, Serialize};

const STEP_NS: u64 = 1_000_000;
const EPOCHS: usize = 8;
const FINAL: usize = 5;
const BATCH: usize = 128;
// Two takes, two fits with validation, two autonomous training-start replays,
// four policies on five fresh starts and rest, four stress cases, one 0.5 ms replay.
pub const MAX_STEPS: u64 = (2 + 2 * EPOCHS + 2 + 4 * (FINAL + 1) + 4 + 2) as u64
    * swing::DECISIONS as u64
    * (swing::PERIOD_NS / STEP_NS);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Previous {
    actions: Vec<Pulse>,
    // None means the author edited their own demonstration. A takeover
    // replays the original pupil up to this decision before recording.
    takeover: Option<u16>,
}

#[derive(Clone, Copy, Debug)]
struct Cursor {
    target: u8,
    motion: Motion,
}

impl Cursor {
    fn new(target: u8) -> Result<Self, String> {
        let start = first_start(Split::Train, target)?;
        Ok(Self {
            target,
            motion: start.motion,
        })
    }

    fn advance(&mut self, pulse: Pulse) -> Result<(), String> {
        let pendulum = Pendulum::default();
        for _ in 0..swing::PERIOD_NS / STEP_NS {
            pendulum.step(&mut self.motion, pulse.torque(), STEP_NS)?;
            if self.motion.angle.abs() > std::f64::consts::FRAC_PI_4 {
                return Err("This hold exceeds 45°. Try a shorter hold or rewind.".into());
            }
        }
        Ok(())
    }
}

fn first_start(split: Split, target: u8) -> Result<Start, String> {
    training::starts(split)
        .into_iter()
        .find(|s| s.target_degrees == target)
        .ok_or_else(|| "Choose a swing of 10°, 20° or 30°.".into())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lesson {
    pub seed: u64,
    pub target_degrees: u8,
    actions: Vec<Pulse>,
    previous: Option<Previous>,
    // A native button press normally advances just the requested hold.
    // Stored lessons and the worker always start from the pinned fixture.
    #[serde(skip)]
    cursor: Option<Cursor>,
}

impl Default for Lesson {
    fn default() -> Self {
        Self {
            seed: 7,
            target_degrees: 20,
            actions: Vec::new(),
            previous: None,
            cursor: None,
        }
    }
}

impl Lesson {
    fn hand_from(&self) -> usize {
        self.previous
            .as_ref()
            .and_then(|p| p.takeover)
            .map_or(0, usize::from)
    }

    fn structural(&self) -> Result<(), String> {
        if !swing::TARGETS.contains(&self.target_degrees) {
            return Err("Choose a swing of 10°, 20° or 30°.".into());
        }
        if self.actions.len() > swing::DECISIONS
            || self.hand_from() > self.actions.len()
            || self
                .previous
                .as_ref()
                .is_some_and(|p| p.actions.is_empty() || p.actions.len() > swing::DECISIONS)
        {
            return Err("The recorded decisions exceed the lesson or its takeover point.".into());
        }
        Ok(())
    }

    /// Cheap admission check. Physical reachability is checked by the worker
    /// against a fresh trial, including any autonomous prefix.
    pub fn validate(&self) -> Result<(), String> {
        self.structural()?;
        if self.hand_from() == self.actions.len() {
            return Err("Record a push or Pass before teaching.".into());
        }
        Ok(())
    }

    fn id(&self) -> Result<Digest, String> {
        Ok(digest(
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        ))
    }

    pub(crate) fn suite(&self) -> Result<Digest, String> {
        let starts = comparison_starts(self.id()?, self.target_degrees);
        crate::geist::fingerprint(&("withheld/hinge/lesson", starts), 32_768).map(|pair| pair.0)
    }

    fn reconstruct(&self, actions: &[Pulse]) -> Result<Cursor, String> {
        let mut cursor = Cursor::new(self.target_degrees)?;
        for &pulse in actions {
            cursor.advance(pulse)?;
        }
        Ok(cursor)
    }

    fn position(&self) -> Result<Cursor, String> {
        self.structural()?;
        match self.cursor {
            Some(cursor) if cursor.target == self.target_degrees => Ok(cursor),
            _ => self.reconstruct(&self.actions),
        }
    }

    /// Each period is a new 20 ms decision. Commit the entire press or
    /// leave the original clip and cursor intact.
    pub fn press(&mut self, sign: i8, periods: u16) -> Result<String, String> {
        let pulse = match sign {
            -1 => Pulse::Negative,
            0 => Pulse::Pass,
            1 => Pulse::Positive,
            _ => return Err("Choose a negative push, Pass or a positive push.".into()),
        };
        let n = usize::from(periods);
        if n == 0 || self.actions.len().saturating_add(n) > swing::DECISIONS {
            return Err("Choose a nonempty hold within the 20 s lesson.".into());
        }
        let mut cursor = self.position()?;
        for _ in 0..n {
            cursor.advance(pulse)?;
        }
        self.actions.extend(std::iter::repeat_n(pulse, n));
        self.cursor = Some(cursor);
        Ok(self.summary())
    }

    pub fn rewind(&mut self, decisions: u16) -> Result<String, String> {
        self.structural()?;
        let n = usize::from(decisions);
        if n == 0 || n > self.actions.len() {
            return Err("Rewind one or more recorded decisions.".into());
        }
        let end = self.actions.len() - n;
        let cursor = self.reconstruct(&self.actions[..end])?;
        match &mut self.previous {
            None => {
                self.previous = Some(Previous {
                    actions: self.actions.clone(),
                    takeover: None,
                })
            }
            Some(Previous {
                takeover: Some(at), ..
            }) => *at = (*at).min(end as u16),
            Some(_) => {}
        }
        self.actions.truncate(end);
        self.cursor = Some(cursor);
        Ok(self.summary())
    }

    /// Take control at a decision in the pupil's training-start rollout.
    /// The worker independently reproduces the prefix before accepting labels.
    pub fn recover(&mut self, report: &Report, decisions: u16) -> Result<String, String> {
        self.validate()?;
        if self.previous.as_ref().is_some_and(|p| p.takeover.is_some()) {
            return Err("Rewind to change this recovery, or begin another lesson.".into());
        }
        let n = usize::from(decisions);
        let evidence = &report.evidence;
        let actions = evidence["learned_actions"]
            .as_array()
            .ok_or("Expected a lesson replay.")?;
        if report.artifact.is_none()
            || evidence["lesson"] != serde_json::json!(self.id()?)
            || actions.len() > swing::DECISIONS
            || n >= actions.len()
        {
            return Err("Choose a decision before the end of this lesson's learned replay.".into());
        }
        let prefix: Vec<Pulse> = actions[..n]
            .iter()
            .map(|value| serde_json::from_value(value.clone()).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let cursor = self.reconstruct(&prefix)?;
        self.previous = Some(Previous {
            actions: std::mem::replace(&mut self.actions, prefix),
            takeover: Some(decisions),
        });
        self.cursor = Some(cursor);
        Ok(self.summary())
    }

    pub fn summary(&self) -> String {
        let cursor = match self.position() {
            Ok(cursor) => cursor,
            Err(why) => return why,
        };
        let n = self.actions.len();
        let last = self.actions.last().map_or("Ready", |pulse| match pulse {
            Pulse::Pass => "Pass",
            Pulse::Negative => "−0.5 N·m",
            Pulse::Positive => "+0.5 N·m",
        });
        format!(
            "{}° goal · {:.2} s / 20 s · {last} · {:.2}° · {:.3} rad/s · {} hand decisions",
            self.target_degrees,
            (n as u64 * swing::PERIOD_NS) as f64 * 1e-9,
            cursor.motion.angle.to_degrees(),
            cursor.motion.rate,
            n - self.hand_from(),
        )
    }
}

struct Trials<'a> {
    stop: &'a dyn Fn() -> bool,
    steps: u64,
}

impl Trials<'_> {
    fn check(&self) -> Result<(), String> {
        if (self.stop)() {
            return Err("Lesson cancelled.".into());
        }
        Ok(())
    }

    fn run(
        &mut self,
        start: Start,
        conditions: Conditions,
        step_ns: u64,
        capture: bool,
        mut policy: impl FnMut(Observation) -> Result<Pulse, String>,
    ) -> Result<Episode, String> {
        let cost = swing::DECISIONS as u64 * (swing::PERIOD_NS / step_ns);
        if self.steps + cost > MAX_STEPS {
            return Err("Lesson solver budget exhausted.".into());
        }
        let episode = swing::trial(start, conditions, step_ns, capture, |o| {
            self.check()?;
            policy(o)
        })?;
        self.steps += u64::from(episode.score.steps);
        Ok(episode)
    }

    fn record(&mut self, start: Start, actions: &[Pulse]) -> Result<Episode, String> {
        let mut sequence = actions.iter().copied();
        let episode = self.run(start, Conditions::Nominal, STEP_NS, true, |_| {
            Ok(sequence.next().unwrap_or(Pulse::Pass))
        })?;
        if episode.frames.len() < actions.len()
            || (episode.score.terminal_failure && episode.frames.len() == actions.len())
        {
            return Err("The clip crosses the 45° safety limit. Rewind and correct it.".into());
        }
        Ok(episode)
    }

    fn pilot(&mut self, start: Start, network: &Network, capture: bool) -> Result<Episode, String> {
        self.run(start, Conditions::Nominal, STEP_NS, capture, |o| {
            network.choose(o).map_err(String::from)
        })
    }
}

#[derive(Serialize)]
struct Fit {
    histogram: [u32; 3],
    selected_epoch: usize,
    validation: Start,
    // Mean cross entropy and independent closed-loop measurements.
    curve: Vec<(f64, Score)>,
}

// Unlike full-episode training, a hand lesson can end at any decision.
// Gather only real hand labels. Neither unforced coasting after release nor
// a pupil's autonomous lead-in is evidence of the demonstrator's intent.
fn fit(
    trials: &mut Trials<'_>,
    clips: &[&[Frame]],
    validation: Start,
    seed: u64,
) -> Result<(Network, Fit), String> {
    let schema = Schema::AngleRateTarget;
    let mut actor = Network::new(schema, seed);
    let mut optimizer = Adam::new(schema);
    let mut grad = vec![0.0; schema.parameters()];
    let mut rng = Random(seed);
    let mut histogram = [0; 3];
    let mut rows = Vec::new();
    for frame in clips.iter().flat_map(|clip| clip.iter()) {
        if !frame.accepted
            || !frame.observation.mask[frame.requested as usize]
            || frame.requested.torque() != frame.applied_nm
        {
            return Err("The chosen hand action was refused or changed.".into());
        }
        histogram[frame.requested as usize] += 1;
        rows.push((
            frame.observation.features(),
            frame.observation.mask,
            frame.requested,
        ));
    }
    if rows.is_empty() {
        return Err("No recorded decisions to learn from.".into());
    }

    let mut curve = Vec::with_capacity(EPOCHS);
    let mut best: Option<(Network, Score, usize)> = None;
    for epoch in 1..=EPOCHS {
        rng.shuffle(&mut rows);
        let mut loss = 0.0;
        for batch in rows.chunks(BATCH) {
            trials.check()?;
            grad.fill(0.0);
            for (x, mask, choice) in batch {
                let forward = actor.forward(x);
                let (mut gradient, log) = distribution(forward.logits, *mask)?;
                loss -= f64::from(log[*choice as usize]);
                gradient[*choice as usize] -= 1.0;
                actor.backward(x, &forward, gradient, &mut grad);
            }
            optimizer.apply(&mut actor, &mut grad, batch.len())?;
        }
        let score = trials.pilot(validation, &actor, false)?.score;
        // Until any epoch succeeds retain the latest fit. Never promote a
        // failure over a passing epoch or trade a success for lower loss.
        if best.as_ref().is_none_or(|(_, previous, _)| {
            !previous.feasible
                || (score.feasible
                    && (score.active_ms, score.work_j) < (previous.active_ms, previous.work_j))
        }) {
            best = Some((actor.clone(), score.clone(), epoch));
        }
        curve.push((loss / rows.len() as f64, score));
    }
    let (selected, _, selected_epoch) = best.ok_or("Missing fitted policy.")?;
    Ok((
        selected,
        Fit {
            histogram,
            selected_epoch,
            validation,
            curve,
        },
    ))
}

#[derive(Serialize)]
struct Pair {
    start: Start,
    passive: Score,
    reference: Score,
    before: Score,
    learned: Score,
}

fn compare(
    trials: &mut Trials<'_>,
    start: Start,
    before: &Network,
    learned: &Network,
) -> Result<Pair, String> {
    let passive = trials.run(start, Conditions::Nominal, STEP_NS, false, |_| {
        Ok(Pulse::Pass)
    })?;
    let reference = trials.run(start, Conditions::Nominal, STEP_NS, false, |o| {
        Ok(swing::teacher(o))
    })?;
    Ok(Pair {
        start,
        passive: passive.score,
        reference: reference.score,
        before: trials.pilot(start, before, false)?.score,
        learned: trials.pilot(start, learned, false)?.score,
    })
}

// A new correction changes the comparison suite. Both versions run on
// identical fresh starts. A disjoint angle stratum for each case guarantees
// distinct starts. Half-bin speed offsets avoid the 24-bit training grid.
fn comparison_starts(id: Digest, target_degrees: u8) -> Vec<Start> {
    let mut rng = Random(u64::from_le_bytes(std::array::from_fn(|i| id[i])));
    let mut out = Vec::with_capacity(FINAL);
    let offset = 0.5 / 16_777_216.0;
    for stratum in 0..FINAL {
        let seed = rng.next();
        let mut source = Random(seed);
        let fraction = (stratum as f64 + f64::from(source.uniform())) / FINAL as f64;
        let angle = (10.0 * fraction - 5.0).to_radians();
        let rate = 0.2 * (f64::from(source.uniform()) + offset) - 0.1;
        let motion = Motion { angle, rate };
        out.push(Start {
            seed,
            split: Split::Final,
            motion,
            target_degrees,
        });
    }
    out
}

/// Train in a worker. Refit both versions from the same initialization so a
/// rewrite removes the old suffix completely. A recovery instead adds labels
/// to the original demonstration from the state where the user took over.
pub fn teach(lesson: &Lesson, stop: impl Fn() -> bool) -> Result<Report, String> {
    lesson.validate()?;
    let mut trials = Trials {
        stop: &stop,
        steps: 0,
    };
    trials.check()?;
    let id = lesson.id()?;
    let target = lesson.target_degrees;
    let start = first_start(Split::Train, target)?;
    let validation = first_start(Split::Validation, target)?;
    let hand_from = lesson.hand_from();
    let hand_until = lesson.actions.len();
    let take = trials.record(start, &lesson.actions)?;
    let hand = &take.frames[hand_from..hand_until];
    let prior = lesson
        .previous
        .as_ref()
        .map(|original| {
            trials
                .record(start, &original.actions)
                .map(|episode| (original, episode))
        })
        .transpose()?;
    let mut clips = Vec::with_capacity(2);
    let (before, initial, change) = if let Some((original, episode)) = &prior {
        let first = &episode.frames[..original.actions.len()];
        let (parent, history) = fit(&mut trials, &[first], validation, lesson.seed)?;
        let change = if original.takeover.is_some() {
            clips.push(first);
            "recovery"
        } else {
            "rewrite"
        };
        (parent, Some(history), change)
    } else {
        (
            Network::new(Schema::AngleRateTarget, lesson.seed),
            None,
            "first fit",
        )
    };
    let old = trials.pilot(start, &before, true)?;
    if hand_from >= old.frames.len()
        || !old.frames[..hand_from]
            .iter()
            .map(|f| f.requested)
            .eq(lesson.actions[..hand_from].iter().copied())
    {
        return Err("The recorded takeover does not match the original pupil.".into());
    }
    clips.push(hand);
    let (learned, history) = fit(&mut trials, &clips, validation, lesson.seed)?;
    let autonomous = trials.pilot(start, &learned, true)?;
    let preview: Vec<_> = take
        .frames
        .iter()
        .zip(&autonomous.frames)
        .map(|(a, b)| (a.at_ns, a.before.angle, b.before.angle))
        .collect();
    let learned_actions: Vec<_> = autonomous.frames.iter().map(|f| f.requested).collect();

    let mut held_out = Vec::with_capacity(FINAL);
    for fresh in comparison_starts(id, target) {
        held_out.push(compare(&mut trials, fresh, &before, &learned)?);
    }
    let rest = compare(&mut trials, Start::rest(target), &before, &learned)?;
    let mut stress = Vec::new();
    let shifted = first_start(Split::Stress, target)?;
    for condition in [
        Conditions::Delayed,
        Conditions::Heavy,
        Conditions::Damped,
        Conditions::Gust,
    ] {
        let episode = trials.run(shifted, condition, STEP_NS, false, |o| {
            learned.choose(o).map_err(String::from)
        })?;
        stress.push((condition, episode.score));
    }
    let refined = if autonomous.score.terminal_failure {
        None
    } else {
        let mut actions = learned_actions.iter().copied();
        let replay = trials.run(start, Conditions::Nominal, STEP_NS / 2, false, |_| {
            actions
                .next()
                .ok_or_else(|| "Incomplete learner replay.".into())
        })?;
        Some(replay.score)
    };

    let passed_before = held_out.iter().filter(|p| p.before.feasible).count();
    let passed = held_out.iter().filter(|p| p.learned.feasible).count();
    let reference = held_out.iter().filter(|p| p.reference.feasible).count();
    let feasible = passed == FINAL
        && rest.learned.feasible
        && autonomous.score.feasible
        && refined.as_ref().is_some_and(|s| s.feasible);
    trials.check()?;
    let artifact = package::export_network(&learned, lesson.seed, false, history.selected_epoch)?;
    let evidence = serde_json::json!({
        "lesson": id, "target_degrees": target, "seed": lesson.seed, "change": change,
        "start": start, "step_ns": STEP_NS, "period_ns": swing::PERIOD_NS,
        "hand_from": hand_from, "hand_until": hand_until,
        "actions": lesson.actions, "hand": hand, "manual": take.score,
        "after_release": "unforced coast excluded from training",
        "initial_fit": initial, "fit": history,
        "before": old.score, "learned": autonomous.score,
        "learned_actions": learned_actions, "preview": preview,
        "held_out": held_out, "rest": rest, "half_step_replay": refined,
        "stress_start": shifted, "stress": stress,
    });
    Ok(Report {
        summary: format!(
            "{target}° {change} · {} hand decisions · held-out passes {passed_before}/{FINAL} before, {passed}/{FINAL} learned, {reference}/{FINAL} energy",
            hand.len(),
        ),
        feasible,
        simulated_steps: trials.steps,
        evidence,
        artifact: Some(artifact),
        checkpoint: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geist::goals::Session;
    use crate::geist::worker::{self, Evidence, InputData, Subject};

    fn lesson() -> Lesson {
        let mut lesson = Lesson::default();
        lesson.press(1, 4).unwrap();
        lesson.press(0, 3).unwrap();
        lesson.press(-1, 2).unwrap();
        lesson
    }

    #[test]
    fn holds_and_rewrites_follow_the_solver_without_serializing_mutable_motion() {
        let mut take = lesson();
        assert_eq!(take.seed, 7);
        assert_eq!(take.target_degrees, 20);
        let bytes = serde_json::to_vec(&take).unwrap();
        let reopened: Lesson = serde_json::from_slice(&bytes).unwrap();
        let suite = Subject::Lesson(take.clone()).offer().unwrap().suite;
        assert_eq!(Subject::Lesson(reopened.clone()).offer().unwrap().suite, suite);
        assert!(reopened.cursor.is_none());
        assert_eq!(take.summary(), reopened.summary());
        assert_eq!(
            take.position().unwrap().motion,
            reopened.position().unwrap().motion
        );
        assert!(take.press(2, 1).is_err());
        assert!(take.press(1, 0).is_err());
        assert!(take.press(0, 992).is_err());
        assert!(take.rewind(10).is_err());
        assert_eq!(serde_json::to_vec(&take).unwrap(), bytes);

        let mut trials = Trials {
            stop: &|| false,
            steps: 0,
        };
        let start = first_start(Split::Train, take.target_degrees).unwrap();
        let recorded = trials.record(start, &take.actions).unwrap();
        assert_eq!(recorded.frames[4].requested, Pulse::Pass);
        assert_eq!(recorded.frames[9].before, take.position().unwrap().motion);
        take.rewind(2).unwrap();
        assert_eq!(take.position().unwrap().motion, recorded.frames[7].before);
        take.press(1, 2).unwrap();
        assert_ne!(Subject::Lesson(take.clone()).offer().unwrap().suite, suite);
        assert_eq!(take.previous.as_ref().unwrap().actions, reopened.actions);
        assert_ne!(take.actions, reopened.actions);
        assert_eq!(take.hand_from(), 0);
        assert!(take.validate().is_ok());
    }

    #[test]
    fn admission_rejects_empty_oversized_and_invalid_recordings() {
        let mut take = Lesson::default();
        assert!(take.validate().is_err());
        take.press(0, 1_000).unwrap();
        assert!(take.validate().is_ok());
        assert!(take.press(1, 1).is_err());
        assert!(teach(&take, || true).is_err());
        take.actions.push(Pulse::Pass);
        assert!(take.validate().is_err());
        take.actions.truncate(1);
        take.target_degrees = 21;
        assert!(take.validate().is_err());
        take.target_degrees = 10;
        take.previous = Some(Previous {
            actions: vec![Pulse::Positive],
            takeover: Some(2),
        });
        assert!(take.validate().is_err());
    }

    #[test]
    fn registered_worker_teaches_only_the_explicit_clip_and_replays_offline() {
        let take = lesson();
        let subject = Subject::Lesson(take.clone());
        let draft = subject.draft();
        let mut session = Session::new(subject.resolve(draft.clone()).unwrap()).unwrap();
        let ticket = session
            .reserve(
                *draft.methods.first().unwrap(),
                *draft.products.first().unwrap(),
                subject.reservation(),
            )
            .unwrap();
        let source = subject.offer().unwrap().base;
        let input = serde_json::to_vec(&InputData {
            subject,
            draft,
            ticket,
        })
        .unwrap();
        let answer = worker::evaluate(&input, &digest(&input)).unwrap();
        let result = worker::decode(&answer, ticket, source).unwrap();
        assert!(result.steps <= MAX_STEPS);
        let Evidence::Learning(report) = result.evidence else {
            panic!("Expected a lesson.")
        };
        let e = &report.evidence;
        assert_eq!(e["fit"]["histogram"], serde_json::json!([3, 2, 4]));
        assert_eq!(e["hand"].as_array().unwrap().len(), 9);
        assert_eq!(e["hand"][4]["requested"], "Pass");
        assert_eq!(e["held_out"].as_array().unwrap().len(), FINAL);
        let preview: Vec<(u64, f64, f64)> = serde_json::from_value(e["preview"].clone()).unwrap();
        let prepared = package::Prepared::open(report.artifact.as_deref().unwrap()).unwrap();
        let start: Start = serde_json::from_value(e["start"].clone()).unwrap();
        let pilot = swing::trial(start, Conditions::Nominal, STEP_NS, true, |o| {
            prepared.choose(o).map_err(String::from)
        })
        .unwrap();
        assert_eq!(preview.len(), pilot.frames.len());
        for ((time, _, angle), frame) in preview.iter().zip(&pilot.frames) {
            assert_eq!((*time, *angle), (frame.at_ns, frame.before.angle));
        }
        assert_eq!(preview[9].1, take.position().unwrap().motion.angle);

        let mut recovery = take.clone();
        recovery.press(-1, 1).unwrap();
        assert!(recovery.recover(&report, 3).is_err());
        let mut recovery = take;
        recovery.recover(&report, 3).unwrap();
        assert!(recovery.validate().is_err());
        assert_eq!(recovery.position().unwrap().motion, pilot.frames[3].before);
        recovery.press(-1, 2).unwrap();
        recovery.press(0, 1).unwrap();
        let updated = teach(&recovery, || false).unwrap();
        assert!(updated.simulated_steps <= MAX_STEPS);
        let changed = &updated.evidence;
        assert_eq!(changed["before"], e["learned"]);
        assert_eq!(changed["fit"]["histogram"], serde_json::json!([4, 4, 4]));
        assert_eq!(changed["hand"][0]["at_ns"], 3 * swing::PERIOD_NS);
        assert_ne!(
            changed["held_out"][0]["start"]["seed"],
            e["held_out"][0]["start"]["seed"]
        );

        recovery.actions[0] = match recovery.actions[0] {
            Pulse::Pass => Pulse::Negative,
            _ => Pulse::Pass,
        };
        assert!(teach(&recovery, || false).unwrap_err().contains("takeover"));
    }
}
