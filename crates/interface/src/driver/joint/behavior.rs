//! One live instance per placed joint. Bench jobs take the store and instance
//! together. Only explicit Save encodes a durable checkpoint. Keep and undo
//! are independent journal edits on the selected shoulder.
pub(super) mod control;
use super::*;
use base64::{Engine, prelude::BASE64_STANDARD};
use bench_castle::Lifetime;
use lince_journal::{
    codec,
    model::{
        Desk, Guard, Revision,
        delegation::design::{Boundary, Change, Permission},
    },
};
use lince_laboratory::geist::{
    Digest,
    adoption::{Branch, Product, Proposal},
    archive, digest,
    learning::{karma, package, swing},
    runtime::{Command, Decision, Freedom, Hinge, Pendulum, Preview, Receipt, Torque},
    short as short_hash,
};
use lince_scene::doc::Occurrence;
use serde::{Deserialize, Serialize};

pub(super) const READ: &str = "Observe shoulder";
pub(super) const BIND: &str = "Bind Welcome";
pub(super) const TORQUE: &str = "Bind shoulder torque";
pub(super) const ENTER: &str = "Visitor enters";
pub(super) const TRY: &str = "Try a push";
pub(super) const NEGATIVE: &str = "−0.5 N·m";
pub(super) const POSITIVE: &str = "+0.5 N·m";
pub(super) const STEP: &str = "Advance 500 ms";
pub(super) const INSPECT: &str = "Check kept policy";
pub(super) const MODEL: &str = "Use kept policy";
pub(super) const RELEASE: &str = "Release shoulder";
pub(super) const SAVE: &str = "Save behavior";
pub(super) const LOAD: &str = "Resume behavior";
pub(super) const KEEP: &str = "Keep shoulder pose";
pub(super) const RESET: &str = "Discard shoulder trial";
pub(super) const UNDO: &str = "Undo kept pose";

const MS: u64 = 1_000_000;
const STEP_NS: u64 = 500 * MS;
const JOINT: &str = "Shoulder";
const UNDO_PREFIX: &str = "shoulder-inverse/1/";

#[derive(Default)]
pub(super) struct Trial {
    generation: u64,
    live: Option<Live>,
}

struct Live {
    base: Revision,
    seen: u64,
    arm: SlotId,
    hinge: Hinge,
    // The swing feature is time since accepted torque, independent of the
    // impulse cooldown. Persist it even if the controller is disconnected.
    last_torque_ns: Option<u64>,
    policy_root: Option<Digest>,
    prepared: Option<Policy>,
    attachment: Option<control::Attachment>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    arm: u128,
    seen: u64,
    preview: Preview,
    last_torque_ns: Option<u64>,
    policy_root: Option<Digest>,
}

fn running(lifetime: &Lifetime) -> Result<(), String> {
    if lifetime.closed() {
        Err("The assembly has closed.".into())
    } else if lifetime.releasing() {
        Err("Releasing the shoulder.".into())
    } else {
        Ok(())
    }
}

impl Trial {
    pub(super) fn discard(&mut self) {
        if let Some(mut live) = self.live.take() {
            live.hinge.release();
        }
    }

    pub(super) fn revalidate(&mut self, store: &ModelStore, arm: SlotId) {
        if self
            .live
            .as_ref()
            .is_some_and(|v| v.arm != arm || v.base != store.revision() || v.seen != store.seen())
        {
            self.discard();
        }
    }

    pub(super) fn line(&self) -> String {
        let Some(live) = &self.live else {
            return "No private trial · select a shoulder binding".into();
        };
        let p = live.hinge.preview();
        let source = match (p.active, p.freedom) {
            (false, _) => "Released",
            (_, Freedom::Observe) => "Observing",
            (_, Freedom::Impulse) => "Welcome",
            _ => "Torque",
        };
        let mut line = format!(
            "{source} · {:.3} s · {:.4} rad · {:.4} rad/s · {:.5} J of input work",
            p.at_ns as f64 * 1e-9,
            p.motion.angle,
            p.motion.rate,
            p.absolute_work_j
        );
        if let (Some(nm), Some(end)) = (p.torque_nm, p.until_ns) {
            line.push_str(&format!(" · {nm:+.3} N·m for {} ms", (end - p.at_ns) / MS));
        } else if p.active
            && let Some(last) = p.last_push_ns
        {
            let left = 5000_u64.saturating_sub((p.at_ns - last) / MS);
            if left > 0 {
                line.push_str(&format!(" · next push in {left} ms"));
            }
        }
        if let Some(attachment) = &live.attachment {
            line.push_str(&format!(" · controller {}", short_hash(attachment.digest)));
        }
        if let Some(root) = live.policy_root {
            line.push_str(&format!(" · policy {}", short_hash(root)));
        }
        line
    }
}

impl Joint {
    pub(super) fn ensure_open(&self) -> Result<(), String> {
        running(&self.lifetime)
    }

    fn keep_trial_pose(&mut self) -> Result<String, String> {
        let live = self
            .trial
            .live
            .as_ref()
            .ok_or("Select a current shoulder binding first.")?;
        let store = self.store.as_mut().ok_or("Assembly closed")?;
        let value = live.hinge.checked_angle(store.document())?;
        let access = live.hinge.access();
        let at = Boundary {
            branch: digest(&access.trial.to_le_bytes()),
            epoch: access.reset,
            step: live.hinge.preview().at_ns / MS,
            grant: access.grant,
        };
        // The joint's persistent history is the ModelStore. The local Desk
        // resolves a single coordinate against the same native design owner
        // used for delegated previews. It receives no topology authority.
        let mut desk = Desk::default();
        let prepared = desk
            .offer_design(
                store,
                None,
                vec![live.arm],
                vec![Permission::Coordinate],
                at,
            )
            .and_then(|offer| {
                offer.prepare(
                    store,
                    &[Change::KeepPose(live.arm, JOINT.into(), value)],
                    &[],
                )
            })
            .map_err(|e| e.to_string())?;
        let inverse = lince_scene::doc::inverses(prepared.operations());
        let note = format!(
            "{UNDO_PREFIX}{}",
            BASE64_STANDARD.encode(codec::encode(&inverse))
        );
        let prepared = prepared.with_local_note(&note).map_err(|e| e.to_string())?;
        running(&self.lifetime)?;
        let done = desk
            .keep_design(store, &prepared, at)
            .map_err(|e| e.to_string())?;
        self.trial.discard();
        Ok(format!("Kept shoulder pose · receipt {}", done.receipt.seq))
    }

    fn undo_trial_pose(&mut self) -> Result<String, String> {
        let store = self.store.as_mut().ok_or("Assembly closed")?;
        let receipt = store
            .receipt_at(store.seen())
            .ok_or("No kept pose to undo")?;
        let text = receipt
            .detail
            .as_deref()
            .and_then(|s| {
                // Existing shoulder receipts carry just the inverse.
                let note = s
                    .strip_prefix("design/1/")
                    .and_then(|rest| rest.split_once('#').map(|(_, note)| note))
                    .unwrap_or(s);
                note.strip_prefix(UNDO_PREFIX)
            })
            .ok_or("No kept pose at the current revision")?;
        let bytes = BASE64_STANDARD
            .decode(text)
            .map_err(|_| "Damaged shoulder inverse")?;
        let ops: Vec<DocOp> = codec::decode(&bytes).map_err(|_| "Damaged shoulder inverse")?;
        let original = Edit {
            request: receipt.request.clone(),
            actor: None,
            ops: lince_scene::doc::inverses(&ops),
        };
        if receipt.actor.is_some()
            || original.digest() != receipt.digest
            || !matches!(
                original.ops.as_slice(),
                [DocOp::Relate { .. }] | [DocOp::Relate { .. }, DocOp::Move { .. }]
            )
            || ops.iter().any(|op| op.slot() != Some(self.ids.arm))
        {
            return Err("The recorded inverse belongs to another edit.".into());
        }
        let guard = Guard::whole(receipt.revision);
        let edit = Edit {
            request: format!("undo-{}", Pid::generate()).into(),
            actor: None,
            ops,
        };
        running(&self.lifetime)?;
        store
            .accept_guarded(&edit, &guard)
            .map_err(|e| e.to_string())?;
        self.trial.discard();
        Ok("Undid the kept pose".into())
    }

    fn behavior(&mut self, action: &str) -> Result<String, String> {
        self.ensure_open()?;
        let store = self.store.as_ref().ok_or("Assembly closed")?;
        self.trial.revalidate(store, self.ids.arm);
        if !matches!(action, SAVE)
            && let Some(live) = &mut self.trial.live
        {
            live.attachment = None;
        }
        match action {
            RESET => {
                self.trial.discard();
                return Ok("Discarded trial · assembly unchanged".into());
            }
            KEEP => return self.keep_trial_pose(),
            UNDO => return self.undo_trial_pose(),
            BIND | READ | TORQUE | LOAD => {
                let grant = self
                    .trial
                    .generation
                    .checked_add(1)
                    .ok_or("Binding limit")?;
                let (mut next, note) = match action {
                    LOAD => {
                        let next = Live::load(&self.dir, store, self.ids.arm, grant)?;
                        if let Some(current) = self.trial.live.as_ref()
                            && current.hinge.preview().active
                            && !current
                                .hinge
                                .access()
                                .rights
                                .contains(next.hinge.access().rights)
                        {
                            return Err(
                                "Select the saved shoulder binding before resuming it.".into()
                            );
                        }
                        (next, "Resumed saved behavior")
                    }
                    _ => {
                        let (freedom, note) = match action {
                            READ => (Freedom::Observe, "Observe only · angle and speed"),
                            BIND => (Freedom::Impulse, "Welcome · one push every 5 s at most"),
                            _ => (Freedom::Torque, "Torque · ±0.5 N·m for 20 ms per press"),
                        };
                        if let Some(live) = self.trial.live.as_mut() {
                            running(&self.lifetime)?;
                            live.hinge.switch(store.document(), grant, freedom)?;
                            live.policy_root = None;
                            live.prepared = None;
                            live.last_torque_ns = None;
                            self.trial.generation = grant;
                            return Ok(note.into());
                        }
                        (Live::bind(store, self.ids.arm, freedom, grant)?, note)
                    }
                };
                if let Err(reason) = running(&self.lifetime) {
                    next.hinge.release();
                    return Err(reason);
                }
                self.trial.discard();
                self.trial.generation = grant;
                self.trial.live = Some(next);
                return Ok(note.into());
            }
            _ => {}
        }
        let live = self
            .trial
            .live
            .as_mut()
            .ok_or("Select a current shoulder binding first.")?;
        let doc = store.document();
        let grant = live.hinge.access().grant;
        match action {
            TRY | ENTER | NEGATIVE | POSITIVE => {
                if !live.hinge.preview().active {
                    return Err("Released · bind the shoulder again before applying input.".into());
                }
                let receipt = match action {
                    ENTER => live.hinge.welcome(doc, grant, true)?,
                    TRY => live
                        .hinge
                        .act(doc, grant, Decision::Apply(Command::Impulse(0.2)))?,
                    _ => {
                        let nm = if action == POSITIVE { 0.5 } else { -0.5 };
                        let command = Command::Torque {
                            nm,
                            duration_ns: swing::PERIOD_NS,
                        };
                        let r = live.hinge.act(doc, grant, Decision::Apply(command))?;
                        if r.accepted {
                            live.last_torque_ns = Some(r.at_ns);
                        }
                        r
                    }
                };
                Ok(describe(receipt))
            }
            STEP => {
                live.hinge.advance(STEP_NS)?;
                Ok("Advanced without new input · 500 ms".into())
            }
            RELEASE => {
                live.hinge.release();
                live.prepared = None;
                Ok("Released · present motion retained".into())
            }
            MODEL | INSPECT => live.policy(&self.dir, doc, &self.lifetime, action == INSPECT),
            SAVE => live.save(&self.dir, store, &self.lifetime),
            _ => Err(format!("Unknown behavior action {action}")),
        }
    }

    pub(super) fn behavior_status(&mut self, action: &str) -> String {
        self.behavior(action).unwrap_or_else(|why| why)
    }
}

fn describe(receipt: Receipt) -> String {
    let result = format!("{:?} · {:?}", receipt.decision, receipt.reason);
    match receipt.applied {
        Some(Command::Impulse(j)) => format!("{result} · {j:+.2} N·m·s · {:+.5} J", receipt.work_j),
        Some(Command::Torque { nm, duration_ns }) => {
            format!("{result} · {nm:+.2} N·m for {} ms", duration_ns / MS)
        }
        _ => format!("{result} · no new input"),
    }
}

impl Live {
    fn bind(store: &ModelStore, arm: SlotId, freedom: Freedom, grant: u64) -> Result<Self, String> {
        let hinge = Hinge::bind(
            store.document(),
            &Occurrence::top(arm),
            JOINT,
            Pendulum::default(),
            freedom,
            grant,
        )?;
        Ok(Self {
            base: store.revision(),
            seen: store.seen(),
            arm,
            hinge,
            last_torque_ns: None,
            policy_root: None,
            prepared: None,
            attachment: None,
        })
    }

    fn save(&self, dir: &Path, store: &ModelStore, lifetime: &Lifetime) -> Result<String, String> {
        let path = dir.join("behavior");
        let mut branch = Branch::open(&path)?;
        let saved = Saved {
            version: 1,
            arm: self.arm.pid().0,
            seen: self.seen,
            preview: self.hinge.preview(),
            last_torque_ns: self.last_torque_ns,
            policy_root: self.policy_root,
        };
        let proposal = Proposal {
            actor: digest(b"local shoulder operator"),
            source: self.base.0,
            transaction: digest(&Pid::generate().0.to_le_bytes()),
            parent: branch.head()?,
            reservations: Default::default(),
            products: [
                (
                    Product::Evidence,
                    serde_json::to_vec(&saved).map_err(|e| e.to_string())?,
                ),
                (Product::Binding, self.hinge.save()?),
            ]
            .into(),
        };
        let root = branch.publish(&proposal, |m| {
            running(lifetime)?;
            if store.revision().0 != m.source || store.seen() != self.seen {
                return Err("Stale shoulder".into());
            }
            Ok(())
        })?;
        let note = if self.attachment.is_some() {
            " · Saved motion. Review the hinge controller again after resuming."
        } else {
            ""
        };
        Ok(format!("Saved behavior {}{note}", short_hash(root)))
    }

    fn load(dir: &Path, store: &ModelStore, arm: SlotId, grant: u64) -> Result<Self, String> {
        let path = dir.join("behavior");
        let branch = Branch::open(&path)?;
        let root = branch.head()?.ok_or("No saved behavior")?;
        let manifest = branch.manifest(root)?;
        let saved: Saved = serde_json::from_slice(&branch.product(root, Product::Evidence)?)
            .map_err(|e| format!("Invalid shoulder checkpoint · {e}"))?;
        if saved.version != 1
            || manifest.source != store.revision().0
            || manifest.actor != digest(b"local shoulder operator")
            || saved.arm != arm.pid().0
            || saved.seen != store.seen()
        {
            return Err("Assembly changed. Bind again.".into());
        }
        let p = saved.preview;
        if p.freedom == Freedom::Both
            || p.model != Pendulum::default()
            || saved
                .last_torque_ns
                .is_some_and(|t| t > p.at_ns || p.freedom != Freedom::Torque)
            || saved.policy_root.is_some() && p.freedom != Freedom::Torque
        {
            return Err("Invalid saved shoulder settings.".into());
        }
        let mut next = Self::bind(store, arm, p.freedom, grant)?;
        let bytes = branch.product(root, Product::Binding)?;
        let resumed = Hinge::reopen_authorized(store.document(), grant, p.freedom, &bytes)?;
        if resumed.access().reads != next.hinge.access().reads || resumed.preview() != p {
            return Err("Saved motion and selected joint differ.".into());
        }
        next.hinge = resumed;
        next.last_torque_ns = saved.last_torque_ns;
        next.policy_root = saved.policy_root;
        Ok(next)
    }
}

/// Prepared weights have no clock or request authority. Reuse them only while
/// this placement still names the checked generation of the Laboratory result.
struct Policy {
    controller: Controller,
    period_ns: u64,
    fit: String,
    target_rad: f64,
}

enum Controller {
    Network(package::Prepared),
    Rule(Box<karma::Controller>),
}

impl Policy {
    fn open(bytes: &[u8], target_degrees: u8) -> Result<Self, String> {
        let (controller, period_ns, fit) = if package::is_wind(bytes) {
            let rule = package::offline_rule(bytes)?;
            let period_ns = rule.rule().period_ns;
            (
                Controller::Rule(Box::new(rule)),
                period_ns,
                "Karma · angle and speed · zero wind".to_owned(),
            )
        } else {
            let network = package::Prepared::open(bytes)?;
            let binding = package::Binding::default();
            let fit = network.compatibility(binding)?;
            let period_ns = fit
                .hold_steps
                .checked_mul(binding.step_ns)
                .ok_or("Invalid cadence")?;
            let input = if fit.clockwise_from_top {
                "clockwise degrees from top"
            } else if fit.shape[1] == 2 {
                "radians from bottom"
            } else if fit.shape[1] == 4 {
                "angle, speed and target"
            } else {
                "angle, speed, target and availability"
            };
            let output = if fit.reverse_output {
                "inverted torque"
            } else {
                "local torque"
            };
            (
                Controller::Network(network),
                period_ns,
                format!(
                    "{input} · {output} · target {target_degrees}° · {} B weights",
                    fit.parameters_bytes
                ),
            )
        };
        if !(MS..=1000 * MS).contains(&period_ns) || !period_ns.is_multiple_of(MS) {
            return Err("Use a model cadence of 1 to 1000 whole milliseconds.".into());
        }
        Ok(Self {
            controller,
            period_ns,
            fit,
            target_rad: f64::from(target_degrees).to_radians(),
        })
    }

    /// Run a whole number of decisions. A 50 ms controller gets 10 complete
    /// intervals. A slower controller always gets at least one full interval.
    /// No torque can leak past the returned boundary.
    fn simulate(
        &self,
        doc: &Document,
        live: &Live,
        lifetime: &Lifetime,
        activate: bool,
    ) -> Result<(Hinge, Option<u64>), String> {
        let grant = live.hinge.access().grant;
        let mut hinge = Hinge::reopen_authorized(doc, grant, Freedom::Torque, &live.hinge.save()?)?;
        if matches!(&self.controller, Controller::Network(_))
            && hinge
                .preview()
                .limits
                .is_some_and(|[low, high]| low > -self.target_rad || high < self.target_rad)
        {
            return Err("The requested swing exceeds the shoulder stops.".into());
        }
        let mut last = live.last_torque_ns;
        let mut instance = match &self.controller {
            Controller::Network(model) if activate => {
                let mut i = model.attach(package::Binding {
                    grant,
                    ..Default::default()
                })?;
                i.activate(grant, true)?;
                Some(i)
            }
            _ => None,
        };
        for _ in 0..(STEP_NS / self.period_ns).max(1) {
            running(lifetime)?;
            let p = hinge.preview();
            let o = swing::Observation {
                motion: p.motion,
                target_rad: self.target_rad,
                elapsed_ns: last.map(|t| p.at_ns - t),
                mask: p.limits.map_or([true; 3], |[low, high]| {
                    [true, p.motion.angle > low, p.motion.angle < high]
                }),
            };
            let decision = match (&self.controller, instance.as_mut()) {
                (Controller::Network(_), Some(i)) => {
                    let request = i
                        .sample(p.at_ns, o.mask)?
                        .ok_or("Unexpected model cadence")?;
                    let (decision, duration) = i.resolve(request, p.at_ns, grant, Some(o))?;
                    if matches!(decision, Decision::Apply(_)) && duration != self.period_ns {
                        return Err("Incompatible torque hold".into());
                    }
                    decision
                }
                (Controller::Network(model), None) => model.choose(o)?.decision(),
                (Controller::Rule(rule), _) => {
                    let nm = rule
                        .torque(p.motion.angle, p.motion.rate, Some(0.))
                        .ok_or("Missing controller input")?;
                    if (nm < 0.0 && !o.mask[1]) || (nm > 0.0 && !o.mask[2]) {
                        Decision::Pass
                    } else {
                        Decision::Apply(Torque(nm))
                    }
                }
            };
            let command = match decision {
                Decision::Apply(t) => Decision::Apply(Command::Torque {
                    nm: t.0,
                    duration_ns: self.period_ns,
                }),
                Decision::Pass => Decision::Pass,
                Decision::Release => return Err("Policy released the shoulder.".into()),
            };
            let receipt = hinge.act(doc, grant, command)?;
            if !receipt.accepted {
                return Err(format!("Policy decision refused · {:?}", receipt.reason));
            }
            if receipt.applied.is_some() {
                last = Some(p.at_ns);
            }
            hinge.advance(self.period_ns)?;
        }
        if let Some(i) = &mut instance {
            i.release();
        }
        Ok((hinge, last))
    }
}

impl Live {
    fn policy(
        &mut self,
        dir: &Path,
        doc: &Document,
        lifetime: &Lifetime,
        inspect: bool,
    ) -> Result<String, String> {
        use lince_laboratory::geist::{learning::Study, worker::Subject};
        let p = self.hinge.preview();
        if p.freedom != Freedom::Torque || !p.active {
            return Err("Bind shoulder torque before applying a kept policy.".into());
        }
        if p.torque_nm.is_some() {
            return Err("Advance past the manual torque hold first.".into());
        }
        let folder = dir
            .parent()
            .and_then(Path::parent)
            .ok_or("No policy directory")?
            .join("geist");
        let branch = Branch::open(&folder)?;
        let root = branch.head()?.ok_or("Keep a policy in Laboratory first.")?;
        if !inspect && self.policy_root.is_some_and(|prior| prior != root) {
            return Err("The kept policy changed. Check kept policy again.".into());
        }
        running(lifetime)?;
        let prepared = if self.policy_root == Some(root) && self.prepared.is_some() {
            None
        } else {
            let capture = archive::reopen(&branch, root)?;
            if !capture.report.feasible {
                return Err("The retained policy failed evaluation.".into());
            }
            let target = match capture.input.subject {
                Subject::Learn(Study::Replay { target_degrees, .. })
                | Subject::Epoch(Study::Replay { target_degrees, .. }) => target_degrees,
                _ => 20,
            };
            let bytes = branch.product(root, Product::Policy)?;
            Some(Policy::open(&bytes, target)?)
        };
        let policy = prepared
            .as_ref()
            .or(self.prepared.as_ref())
            .ok_or("No policy loaded")?;
        // Rehearse from this exact state. The active path must reproduce the
        // angle, work, timing and last accepted input before moving the trial.
        let (shadow, last) = policy.simulate(doc, self, lifetime, false)?;
        let trial = shadow.preview();
        if branch.head()? != Some(root) {
            return Err("The kept policy changed during the trial.".into());
        }
        let result = if inspect {
            format!(
                "Checked {} · {} · {} ms · trial angle {:.4} rad",
                short_hash(root),
                policy.fit,
                policy.period_ns / MS,
                trial.motion.angle
            )
        } else {
            let (next, accepted) = policy.simulate(doc, self, lifetime, true)?;
            if trial != next.preview() || last != accepted || trial.torque_nm.is_some() {
                return Err("The live policy disagrees with its private trial.".into());
            }
            if branch.head()? != Some(root) {
                return Err("The kept policy changed during the trial.".into());
            }
            running(lifetime)?;
            self.hinge = next;
            self.last_torque_ns = accepted;
            format!(
                "Offline policy {} · {} ms · {:.5} J of input work",
                short_hash(root),
                (trial.at_ns - p.at_ns) / MS,
                trial.absolute_work_j - p.absolute_work_j
            )
        };
        if prepared.is_some() {
            self.prepared = prepared;
        }
        self.policy_root = Some(root);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trial(joint: &Joint) -> Preview {
        joint.trial.live.as_ref().unwrap().hinge.preview()
    }

    #[test]
    fn release_keep_and_undo_are_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let mut joint = Joint::open(dir.path()).unwrap();
        let before = joint.doc().clone();
        joint.behavior(BIND).unwrap();
        joint.behavior(ENTER).unwrap();
        assert_eq!(trial(&joint).motion.rate, 0.2);
        assert!(joint.behavior(ENTER).unwrap().starts_with("Pass · Passed"));
        joint.behavior(STEP).unwrap();
        let moving = trial(&joint);
        assert_ne!(moving.motion.angle, 0.);
        joint.behavior(RELEASE).unwrap();
        assert!(!trial(&joint).active);
        assert_eq!(trial(&joint).motion, moving.motion);
        assert_eq!(joint.doc(), &before);
        joint.behavior(KEEP).unwrap();
        let pose = shoulder(joint.doc(), joint.ids.arm).unwrap();
        assert_eq!(pose.value, moving.motion.angle);
        assert_eq!(pose.writer, Writer::Dynamics);
        assert!(joint.trial.live.is_none());
        assert!(
            joint
                .store
                .as_ref()
                .unwrap()
                .receipt_at(1)
                .unwrap()
                .detail
                .as_deref()
                .is_some_and(|d| d.starts_with("design/1/") && d.contains(UNDO_PREFIX))
        );
        drop(joint);

        let mut reopened = Joint::open(dir.path()).unwrap();
        reopened.behavior(UNDO).unwrap();
        assert_eq!(reopened.doc(), &before);
        assert!(reopened.behavior(UNDO).is_err());
        assert_eq!(reopened.store.as_ref().unwrap().receipts().count(), 2);
    }

    #[test]
    fn observe_does_not_act_and_release_withdraws_a_pending_manual_hold() {
        let dir = tempfile::tempdir().unwrap();
        let mut joint = Joint::open(dir.path()).unwrap();
        joint.behavior(READ).unwrap();
        let start = trial(&joint);
        assert!(joint.behavior(TRY).unwrap().contains("Forbidden"));
        assert!(joint.behavior(KEEP).is_err());
        assert_eq!(trial(&joint), start);
        joint.behavior(TORQUE).unwrap();
        assert!(joint.behavior(TRY).unwrap().contains("Forbidden"));
        joint.behavior(NEGATIVE).unwrap();
        assert_eq!(trial(&joint).torque_nm, Some(-0.5));
        joint.behavior(SAVE).unwrap();
        joint.behavior(RELEASE).unwrap();
        joint.behavior(STEP).unwrap();
        assert_eq!(trial(&joint).motion, start.motion);
        joint.behavior(RESET).unwrap();
        joint.behavior(LOAD).unwrap();
        let resumed = joint.trial.live.as_ref().unwrap();
        assert_eq!(resumed.last_torque_ns, Some(0));
        assert_eq!(resumed.hinge.preview().until_ns, Some(swing::PERIOD_NS));
        joint.behavior(STEP).unwrap();
        assert!(trial(&joint).motion.angle < 0.);
        assert_eq!(trial(&joint).torque_nm, None);
        assert!(trial(&joint).absolute_work_j > 0.);
        assert_eq!(joint.store.as_ref().unwrap().seen(), 0);
    }

    #[test]
    fn switching_live_roles_keeps_motion_and_cannot_import_a_wider_grant() {
        let dir = tempfile::tempdir().unwrap();
        let mut joint = Joint::open(dir.path()).unwrap();
        joint.behavior(BIND).unwrap();
        joint.behavior(ENTER).unwrap();
        joint.behavior(STEP).unwrap();
        joint.behavior(SAVE).unwrap();
        let moving = trial(&joint);
        joint.behavior(TORQUE).unwrap();
        assert_eq!(trial(&joint).motion, moving.motion);
        joint.behavior(POSITIVE).unwrap();
        assert!(joint.behavior(MODEL).unwrap_err().contains("manual torque"));
        joint.behavior(READ).unwrap();
        assert_eq!(trial(&joint).torque_nm, None);
        assert!(joint.behavior(LOAD).is_err());
        assert_eq!(trial(&joint).motion, moving.motion);
        joint.behavior(BIND).unwrap();
        assert_eq!(trial(&joint), moving);
        assert!(joint.behavior(TRY).unwrap().contains("Cooldown"));
    }

    #[test]
    fn a_new_selection_or_edit_retires_the_old_trial_and_undo() {
        let dir = tempfile::tempdir().unwrap();
        let mut joint = Joint::open(dir.path()).unwrap();
        joint.behavior(BIND).unwrap();
        joint.behavior(TRY).unwrap();
        joint.behavior(SAVE).unwrap();
        joint.behavior(STEP).unwrap();
        let selected = joint.ids.arm;
        joint.ids.arm = joint.ids.carriage;
        assert!(joint.behavior(KEEP).is_err());
        assert!(joint.behavior(LOAD).is_err());
        assert!(joint.trial.live.is_none());
        joint.ids.arm = selected;
        joint.behavior(LOAD).unwrap();
        assert_eq!(trial(&joint).motion.rate, 0.2);
        assert!(joint.behavior(TRY).unwrap().contains("Cooldown"));
        joint.behavior(STEP).unwrap();
        joint.behavior(KEEP).unwrap();
        joint.behavior(BIND).unwrap();
        joint.act(LIMIT, &[]);
        let after = joint.doc().clone();
        assert!(joint.behavior(UNDO).is_err());
        assert!(joint.behavior(LOAD).is_err());
        assert!(joint.behavior(STEP).is_err());
        assert_eq!(joint.doc(), &after);
    }

    #[test]
    fn rehearsing_a_policy_and_losing_the_item_never_publish_motion() {
        use lince_laboratory::geist::learning::network::{Network, Schema};
        let dir = tempfile::tempdir().unwrap();
        let mut joint = Joint::open(dir.path()).unwrap();
        joint.behavior(TORQUE).unwrap();
        let network = Network::new(Schema::WithAvailability, 11);
        let bytes = package::export_network(&network, 11, false, 0).unwrap();
        let policy = Policy::open(&bytes, 20).unwrap();
        let live = joint.trial.live.as_ref().unwrap();
        let (shadow, last) = policy
            .simulate(joint.doc(), live, &joint.lifetime, false)
            .unwrap();
        let (run, accepted) = policy
            .simulate(joint.doc(), live, &joint.lifetime, true)
            .unwrap();
        assert_eq!(shadow.preview(), run.preview());
        assert_eq!(last, accepted);
        assert_eq!(run.preview().at_ns, STEP_NS);
        assert_eq!(run.preview().torque_nm, None);
        assert_eq!(trial(&joint).at_ns, 0);
        joint.lifetime.request_release();
        assert!(
            policy
                .simulate(joint.doc(), live, &joint.lifetime, true)
                .is_err()
        );
        assert_eq!(trial(&joint).at_ns, 0);
        joint.lifetime.close();
        assert!(
            policy
                .simulate(joint.doc(), live, &joint.lifetime, true)
                .is_err()
        );
        assert!(joint.behavior(SAVE).is_err());
        assert!(joint.behavior(KEEP).is_err());
        assert_eq!(joint.store.as_ref().unwrap().seen(), 0);
    }
}
