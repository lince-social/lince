//! A finite group experiment. All policy inputs are observations at issue
//! time. Delivery, expiry, motion and actor changes are independent events.
use super::*;
use crate::geist::runtime::{Reply, Request};
use serde_json::{Value as Json, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaStudy {
    mode: Mode,
    half_m: [f64; 3],
    margin_m: f64,
    remember_ms: u64,
    action_budget: usize,
    bodies: Vec<Initial>,
    boundaries: Vec<Boundary>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Mode { Listed, Inside, Both, Either }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Initial {
    id: u64,
    incarnation: u64,
    board: Board,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Boundary {
    at_ms: u64,
    elapsed_ms: u64,
    centre_m: [f64; 3],
    #[serde(default)]
    angle_rad: f64,
    members: Vec<MemberInput>,
    #[serde(default)]
    renew: Vec<u64>,
    #[serde(default)]
    ask: Vec<Issue>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum AccessState { Granted, Pending, Unavailable }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberInput {
    id: u64,
    xy_m: [f64; 2],
    listed: bool,
    excluded: bool,
    grant: AccessState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Issue {
    id: u64,
    target_m: f64,
    /// Zero-based ordinal of the boundary where the result arrives.
    deliver: usize,
    valid_ms: u64,
    wall_budget_ms: u64,
    #[serde(default)]
    depends_on_set: bool,
    #[serde(default)]
    release_on_miss: bool,
}

struct Pending {
    who: Subject,
    request: Request,
    answer: Reply,
    deliver: usize,
    set: Option<u64>,
}

fn time(ms: u64) -> Result<u64, String> {
    ms.checked_mul(MS).ok_or_else(|| "Clock overflow".to_owned())
}

impl AreaStudy {
    pub fn evaluate(self) -> Result<Json, String> {
        if self.bodies.is_empty() || self.bodies.len() > 64 || self.boundaries.is_empty()
            || self.bodies.len() * self.boundaries.len() > 2048
            || self.action_budget > 2048 || self.boundaries[0].at_ms != 0
            || self.boundaries.windows(2).any(|w| {
                w[0].at_ms > w[1].at_ms || w[0].elapsed_ms > w[1].elapsed_ms
            })
            || self.boundaries.iter().any(|b| b.members.len() > self.bodies.len()
                || b.renew.len() > self.bodies.len() || b.ask.len() > self.bodies.len()
                || b.at_ms > 60_000 || b.at_ms * self.bodies.len() as u64 > 100_000)
        {
            return Err("Choose one to 64 boards, ordered clocks starting at zero and a bounded study".into());
        }
        let access = Access {
            trial: 1, branch: 1, reset: 1, binding: 1, grant: 1, membership: 1,
            actor: 1, delegator: 2, reads: digest(b"private/board/mass,height,speed/v1"),
            rights: Rights::READ.with(Rights::LIFT),
        };
        let retention = if self.remember_ms == 0 { Retention::Forget }
            else { Retention::RememberFor(time(self.remember_ms)?) };
        let cohort = Cohort::new(access, retention).map_err(|e| format!("{e:?}"))?;
        let mut owner = LiftGroup::new(cohort, 0, self.action_budget);
        let mut ordinary = LiftGroup::new(
            Cohort::new(access, Retention::Forget).map_err(|e| format!("{e:?}"))?, 0, 0);
        let mut bodies = BTreeMap::new();
        for initial in self.bodies {
            let who = Subject { id: initial.id.into(), incarnation: initial.incarnation };
            if initial.id == 0 || initial.incarnation == 0 || bodies.insert(initial.id, who).is_some() {
                return Err("Choose unique nonzero subject identities and incarnations".into());
            }
            owner.attach(who, initial.board)?;
            ordinary.attach(who, initial.board)?;
        }
        let subject = |id| bodies.get(&id).copied().ok_or("Unknown board identity");
        let mode = match self.mode {
            Mode::Listed => Selection::Listed, Mode::Inside => Selection::Inside,
            Mode::Either => Selection::Either, Mode::Both => Selection::Both,
        };
        let mut revisions = Revisions { geometry: 1, filter: 1, permission: 1, role: 1 };
        let mut pending = Vec::<Pending>::new();
        let mut log = Vec::new();
        for (index, b) in self.boundaries.iter().enumerate() {
            let now = time(b.at_ms)?;
            let elapsed = time(b.elapsed_ms)?;
            let mut receipts = Vec::new();
            owner.advance_recorded(now, |r| receipts.push(r))?;
            ordinary.advance_to(now)?;
            receipts.extend(owner.expire(elapsed)?);
            let mut members = Vec::with_capacity(b.members.len());
            for item in &b.members {
                members.push(Candidate {
                    subject: subject(item.id)?, point_m: [item.xy_m[0], item.xy_m[1], 0.],
                    listed: item.listed, excluded: item.excluded, permission: match item.grant {
                        AccessState::Granted => Permission::Granted,
                        AccessState::Pending => Permission::Pending,
                        AccessState::Unavailable => Permission::Unavailable,
                    },
                });
            }
            let renew = b.renew.iter().map(|&id| subject(id)).collect::<Result<BTreeSet<_>, _>>()?;
            revisions.geometry += 1;
            revisions.permission += u64::from(!renew.is_empty());
            let [x, y, z_m] = b.centre_m;
            let volume = Volume { frame: Frame::new([x, y], b.angle_rad), z_m,
                half_m: self.half_m, margin_m: self.margin_m };
            let changes = owner.update_scoped(revisions, volume, mode, &members, Some(&renew))?;
            receipts.extend_from_slice(owner.cohort().retired());
            let set = owner.cohort().set_revision();
            let mut requests = Vec::new();
            let mut rejected = Vec::new();
            for job in &pending {
                if job.set.is_some_and(|revision| revision != set)
                    && let Some(host) = owner.cohort.host(job.who)
                    && host.pending() == Some(job.request)
                    && let Some(r) = host.retire(now, Reason::Changed)
                {
                    receipts.push(r);
                }
            }
            let mut asked = BTreeSet::new();
            for issue in &b.ask {
                let who = subject(issue.id)?;
                if !asked.insert(who) || issue.deliver < index || issue.deliver >= self.boundaries.len()
                    || !issue.target_m.is_finite() || issue.valid_ms == 0 || issue.wall_budget_ms == 0
                {
                    return Err("Use one valid request per actor and an explicit delivery boundary".into());
                }
                let window = Window {
                    observed_ns: now, apply_ns: now,
                    until_ns: now.checked_add(time(issue.valid_ms)?).ok_or("Decision time overflow")?,
                    wall_deadline_ns: elapsed.checked_add(time(issue.wall_budget_ms)?).ok_or("Wall time overflow")?,
                    release_on_miss: issue.release_on_miss, offline: false,
                };
                let old = owner.cohort.host(who).and_then(|host| host.pending());
                match owner.ask(who, index as u64 + 1, window) {
                    Ok((request, observation)) => {
                        if old.is_some()
                            && let Some(receipt) = owner.cohort.host(who).and_then(|host| host.recent().back().copied())
                        {
                            receipts.push(receipt);
                        }
                        requests.push(json!({"id":issue.id,"window":window,
                            "generation":request.ticket.membership,"event":request.event,
                            "set":issue.depends_on_set.then_some(set),"observation":observation}));
                        let command = Command::Lift {
                            newtons: observation.hover(issue.target_m), duration_ns: 20 * MS,
                        };
                        pending.push(Pending { who, request, answer: request.reply(Decision::Apply(command)),
                            deliver: issue.deliver, set: issue.depends_on_set.then_some(set) });
                    }
                    Err(reason) => rejected.push(json!({"id":issue.id,"at":"issue","reason":reason})),
                }
            }
            pending.retain(|job| {
                if job.deliver != index { return true; }
                match owner.answer(job.who, access.actor, job.answer, elapsed) {
                    Ok(receipt) => receipts.push(receipt),
                    Err(reason) => rejected.push(json!({"id":job.who.id as u64,"at":"delivery",
                        "event":job.request.event,"generation":job.request.ticket.membership,"reason":reason})),
                }
                false
            });
            let mut sample = Vec::new();
            for (&id, &who) in &bodies {
                let Some(status) = owner.cohort().status(who) else { continue };
                let mut row = json!({"id":id,"status":format!("{status:?}")});
                if status == membership::Status::Included {
                    let (board, newtons) = owner.measure(who)?;
                    row["state"] = json!(board);
                    row["ordinary"] = json!(ordinary.measure(who)?.0);
                    row["lift_n"] = json!(newtons);
                    row["holding"] = json!(owner.holding(who));
                    row["visits"] = json!(owner.cohort().visits(who));
                    row["generation"] = json!(owner.cohort().tracker.generation(who));
                }
                sample.push(row);
            }
            let changes = changes.iter().map(|c| json!({
                "id":c.subject.id as u64, "incarnation":c.subject.incarnation,
                "generation":c.generation,"at_ns":c.at_ns,
                "transition":format!("{:?}",c.transition),"cause":format!("{:?}",c.cause),
                "transient":c.transient
            })).collect::<Vec<_>>();
            log.push(json!({"at_ns":now,"elapsed_ns":elapsed,"set_revision":set,
                "changes":changes,"requests":requests,"receipts":receipts,
                "rejected":rejected,"members":sample,"remaining":owner.remaining()}));
        }
        Ok(json!({"boundaries":log,"issued_at":"simulation boundary",
            "wall_clock":"supplied elapsed_ms","ordinary":"same bodies without lift"}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_member_renewal_retires_only_the_affected_and_ranked_replies() {
        let members = (1..=4).map(|id| MemberInput { id, xy_m: [0.,0.], listed: true,
            excluded: false, grant: AccessState::Granted }).collect::<Vec<_>>();
        let frame = |at_ms| Boundary {
            at_ms, elapsed_ms: at_ms, centre_m: [0., 0., 1.], angle_rad: 0.,
            members: members.clone(), renew: Vec::new(), ask: Vec::new(),
        };
        let mut initial = frame(0);
        initial.ask = (1..=4).map(|id| Issue { id, target_m: 1., deliver: 2,
            valid_ms: if id == 4 { 5 } else { 40 }, wall_budget_ms: 100,
            release_on_miss: false, depends_on_set: id == 3 }).collect();
        let mut revised = frame(10);
        revised.renew = vec![2];
        let branches = AreaStudy {
            mode: Mode::Inside, half_m: [1.;3], margin_m: 0.02, remember_ms: 500,
            action_budget: 32,
            bodies: (1..=4).map(|id| Initial { id, incarnation: 1,
                board: Board { mass_kg:0.2, height_m:0.9, speed_m_s:0. } }).collect(),
            boundaries: vec![initial, revised, frame(20), frame(40)],
        }.evaluate().unwrap();
        let b = &branches["boundaries"];
        assert_eq!(b[0]["members"][0]["generation"], b[1]["members"][0]["generation"]);
        assert_ne!(b[0]["members"][1]["generation"], b[1]["members"][1]["generation"]);
        assert_eq!(b[1]["receipts"][0]["reason"], "Expired");
        assert_eq!(b[1]["receipts"][0]["at_ns"], 5 * MS);
        assert_eq!(b[1]["receipts"][1]["reason"], "Released");
        assert_eq!(b[1]["receipts"][2]["reason"], "Changed");
        assert_eq!(b[2]["members"][0]["holding"], true);
        assert_eq!(b[2]["rejected"].as_array().unwrap().len(), 3);
        assert_eq!(b[3]["members"][0]["holding"], false);
        assert_eq!(b[3]["remaining"], 31);
    }

    #[test]
    fn reserved_boundary_matches_checked_and_restores_earlier_receiver() {
        use lince_kernel::{Master, master::Input};
        fn plant() -> Master {
            let mut master = Master::new();
            for _ in 0..2 {
                master.add(Box::new(Vertical::new(Board {
                    mass_kg:0.2, height_m:1., speed_m_s:0.,
                })));
            }
            master
        }
        let mut regular = plant();
        let mut master = plant();
        let mut prepared = master.prepare_boundary(vec![(0,0),(1,0)]).unwrap();
        assert!(prepared.bounded());
        let first = Input { domain:0, port:0, value:Value::Real(2.) };
        let bad = Input { domain:1, port:0, value:Value::Real(5.) };
        let initial = regular.state_hashes();
        assert!(prepared.batch(&[first,bad]).is_err());
        assert_eq!(prepared.state_hashes(), initial);
        for t in [0, 5, 16, 20] {
            let action = [first, Input { domain:1, ..first }];
            regular.batch(&action).unwrap();
            prepared.batch(&action).unwrap();
            regular.try_advance_to(t * MS).unwrap();
            prepared.try_advance_to(t * MS).unwrap();
            assert_eq!(prepared.now(), regular.now());
            assert_eq!(prepared.state_hashes(), regular.state_hashes());
        }
    }
}
