//! Transfer a controller trained in the Hinge simulator to the private
//! shoulder. Reuse its numerical observation contract, then recheck every
//! proposal through the actual hinge's current occurrence and torque grant.
use super::*;
use crate::driver::action_binding::controller::policy::Policy as Source;
use lince_laboratory::geist::control::{
    Decision as Outcome, Mode,
    store::{self, Snapshot},
    trial::World as Simulator,
};

pub(in crate::driver::joint) const SHARE_MOTION: &str = "Send shoulder motion to Geist";
pub(in crate::driver::joint) const TEACH_MOTION: &str = "Teach shoulder torque";
pub(in crate::driver::joint) const REVIEW_MOTION: &str = "Review hinge controller";
pub(in crate::driver::joint) const DRIVE_MOTION: &str = "Run hinge controller";

pub(super) struct Attachment {
    pub(super) digest: Digest,
    grant: u64,
    before: Preview,
    expected: Preview,
    target: f64,
    start: u64,
    policy: Option<Source>,
}

fn snapshot(p: Preview, target_rad: f64, continuing: bool) -> Result<Snapshot, String> {
    if !p.active || p.freedom != Freedom::Torque {
        return Err("Bind shoulder torque first".into());
    }
    if p.torque_nm.is_some() && !continuing {
        return Err("Advance past the current torque hold first".into());
    }
    if !target_rad.is_finite()
        || p.limits
            .is_some_and(|[lo, hi]| target_rad < lo || target_rad > hi)
    {
        return Err("Choose a target angle within the shoulder limits".into());
    }
    Simulator::Hinge {
        body: p.model,
        start: p.motion,
        target_rad,
        wind_nm: 0.,
    }
    .snapshot()
}

fn proceed(
    doc: &Document,
    hinge: &mut Hinge,
    decision: Decision<Command>,
    period: u64,
) -> Result<Option<u64>, String> {
    let grant = hinge.access().grant;
    let result = hinge.act(doc, grant, decision)?;
    if !result.accepted {
        return Err(format!(
            "Shoulder refused the command · {:?}",
            result.reason
        ));
    }
    hinge.advance(period)?;
    Ok(result.applied.map(|_| result.at_ns))
}

impl Joint {
    pub(in crate::driver::joint) fn motion(
        &mut self,
        action: &str,
        fields: &[String],
    ) -> Result<String, String> {
        self.ensure_open()?;
        let store = self.store.as_ref().ok_or("No open assembly")?;
        self.trial.revalidate(store, self.ids.arm);
        let live = self
            .trial
            .live
            .as_mut()
            .ok_or("Bind shoulder torque first")?;
        let doc = store.document();
        let grant = live.hinge.access().grant;
        let p = live.hinge.preview();
        let target = fields
            .get(1)
            .and_then(|s| s.trim().parse::<f64>().ok())
            .ok_or("Enter a target angle")?
            .to_radians();
        // Only the same reviewed policy can replace an unexpired command.
        // Below, it must still match the exact previous state and grant.
        let continuing =
            action == DRIVE_MOTION && live.attachment.as_ref().is_some_and(|a| a.policy.is_some());
        let mut snap = snapshot(p, target, continuing)?;
        let lab = self
            .dir
            .parent()
            .and_then(Path::parent)
            .ok_or("No Laboratory folder")?
            .join("geist");
        if action == SHARE_MOTION {
            store::offer(&lab, &snap)?;
            return Ok("Sent the shoulder angle, rate, target and zero wind to Geist. Choose Use selection.".into());
        }
        let mut hinge = Hinge::reopen_authorized(doc, grant, Freedom::Torque, &live.hinge.save()?)?;
        if action == TEACH_MOTION {
            let nm = fields
                .get(3)
                .and_then(|s| s.trim().parse::<f64>().ok())
                .ok_or("Enter a torque in N·m")?;
            let episode = fields
                .get(4)
                .and_then(|s| s.trim().parse::<u64>().ok())
                .ok_or("Choose a teaching episode")?;
            let applied = proceed(
                doc,
                &mut hinge,
                Decision::Apply(Command::Torque {
                    nm,
                    duration_ns: swing::PERIOD_NS,
                }),
                swing::PERIOD_NS,
            )?;
            let inputs = snap
                .values
                .iter()
                .copied()
                .collect::<Option<Vec<_>>>()
                .ok_or("Missing motion reading")?;
            running(&self.lifetime)?;
            store::capture(&lab, &snap.schema, &inputs, Some(&[nm]), episode)?;
            live.attachment = None;
            live.policy_root = None;
            live.prepared = None;
            live.hinge = hinge;
            live.last_torque_ns = applied;
            return Ok(format!(
                "Recorded shoulder episode {episode} · {nm:+.3} N·m for {} ms",
                swing::PERIOD_NS / MS
            ));
        }
        let deployment = store::attached(&lab, &snap.schema)?;
        let socket = fields.get(5).map_or("", |v| v.trim());
        let digest = deployment.identity(socket)?;
        let binding = deployment.binding();
        let period = binding.period_ns;
        let hold = binding.hold_ns;
        if !period.is_multiple_of(MS)
            || !hold.is_multiple_of(MS)
            || period > 1000 * MS
            || hold > 1000 * MS
            || binding.actions.len() != 1
        {
            return Err(
                "Map one torque command with period and hold of 1 to 1000 whole milliseconds"
                    .into(),
            );
        }
        let review = action == REVIEW_MOTION;
        let count = if review {
            1
        } else {
            fields
                .get(2)
                .and_then(|s| s.trim().parse::<u64>().ok())
                .filter(|n| (1..=1024).contains(n))
                .ok_or("Run 1 to 1024 hinge periods")?
        };
        let mut attached = if review {
            live.attachment = None;
            Attachment {
                digest,
                grant,
                before: p,
                expected: p,
                target,
                start: p.at_ns,
                policy: None,
            }
        } else {
            let a = live
                .attachment
                .take()
                .ok_or("Review the hinge controller before running it")?;
            if a.grant != grant || a.digest != digest || a.before != p || a.target != target {
                return Err("The hinge, controller or target changed. Review it again.".into());
            }
            a
        };
        let first = attached.policy.is_none();
        let mut source = match attached.policy.take() {
            Some(s) => s,
            None => deployment.controller(&snap, Mode::Shadow, socket)?,
        };
        let mut last = live.last_torque_ns;
        for index in 0..count {
            running(&self.lifetime)?;
            let now = hinge.preview();
            snap.values[0] = Some(now.motion.angle);
            snap.values[1] = Some(now.motion.rate);
            let time = now
                .at_ns
                .checked_sub(attached.start)
                .ok_or("Invalid shoulder clock")?;
            let answer = source.tick(&mut snap, time, || {
                self.lifetime.closed() || self.lifetime.releasing()
            })?;
            let decision = if let Some(c) = source.commands().first() {
                Decision::Apply(Command::Torque {
                    nm: c.value,
                    duration_ns: hold,
                })
            } else if answer == Outcome::Expired {
                Decision::Release
            } else {
                Decision::Pass
            };
            if let Some(at) = proceed(doc, &mut hinge, decision, period)? {
                last = Some(at);
            }
            if index == 0
                && first
                && !review
                && socket.is_empty()
                && hinge.preview() != attached.expected
            {
                return Err("The hinge's first step differs from review".into());
            }
        }
        let result = hinge.preview();
        if store::attached(&lab, &snap.schema)?.identity(socket)? != digest {
            return Err("The attached controller changed during the run".into());
        }
        running(&self.lifetime)?;
        let verb = if review {
            attached.expected = result;
            "Reviewed hinge controller"
        } else {
            live.hinge = hinge;
            live.last_torque_ns = last;
            live.policy_root = None;
            live.prepared = None;
            attached.before = result;
            attached.policy = Some(source);
            "Ran hinge controller"
        };
        live.attachment = Some(attached);
        Ok(format!(
            "{verb} · {} · {} ms · {:.5} rad · {:.5} rad/s · {:.6} J input work",
            short_hash(digest),
            (result.at_ns - p.at_ns) / MS,
            result.motion.angle,
            result.motion.rate,
            result.absolute_work_j - p.absolute_work_j
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_laboratory::geist::control::{Deployment, model::Model, store::Preview as First};
    #[test]
    fn controller_transfers_to_real_motion_and_explicit_keep() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("workspace-joint").join("one");
        std::fs::create_dir_all(&dir).unwrap();
        let lab = tmp.path().join("geist");
        let mut owner = Joint::open(&dir).unwrap();
        let before = owner.doc().clone();
        let fields = ["0", "20", "5", "0.25", "14", ""].map(String::from);
        owner.behavior(READ).unwrap();
        assert!(owner.motion(DRIVE_MOTION, &fields).is_err());
        owner.behavior(TORQUE).unwrap();
        owner.motion(TEACH_MOTION, &fields).unwrap();
        owner.motion(SHARE_MOTION, &fields).unwrap();
        let recording = store::recording(&lab).unwrap();
        assert_eq!(recording.rows[0].episode, 14);
        let model = Model::rule("0.25", 4, 1).unwrap();
        let mut d = Deployment::direct(recording.snapshot.schema.clone(), model, 20 * MS).unwrap();
        // A following run may renew only this controller's own pending hold.
        d.binding.hold_ns = 40 * MS;
        let first = First::run(&d, &recording.snapshot).unwrap();
        store::keep(&lab, None, &d, &first, "trained simulator", || false).unwrap();
        owner.motion(REVIEW_MOTION, &fields).unwrap();
        let preview = |j: &Joint| j.trial.live.as_ref().unwrap().hinge.preview();
        let at = preview(&owner).at_ns;
        owner.motion(DRIVE_MOTION, &fields).unwrap();
        owner.motion(DRIVE_MOTION, &fields).unwrap();
        assert_eq!(preview(&owner).at_ns, at + 200 * MS);
        assert!(preview(&owner).motion.angle > 0.);
        assert_eq!(preview(&owner).torque_nm, Some(0.25));
        assert_eq!(preview(&owner).until_ns, Some(at + 220 * MS));
        assert_eq!(owner.doc(), &before);
        owner.behavior(RELEASE).unwrap();
        assert_eq!(preview(&owner).torque_nm, None);
        owner.behavior(KEEP).unwrap();
        assert_ne!(owner.doc(), &before);
        owner.behavior(UNDO).unwrap();
        assert_eq!(owner.doc(), &before);
    }
}
