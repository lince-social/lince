//! One native vertical domain per occurrence. A reply is addressed by the
//! occurrence and activation, never by its position in the latest selection.
use super::*;
use crate::geist::runtime::{Reply, Request};
use lince_kernel::{DomainId, Master};
use membership::{Arbiter, Channel, Group};

pub struct LiftGroup {
    pub(super) cohort: Cohort,
    clock: Master,
    boards: BTreeMap<Subject, (DomainId, f64)>,
    leases: Arbiter,
    remaining: usize,
}

fn channel(subject: Subject) -> Channel {
    Channel { subject, port: 0 }
}

fn read(clock: &Master, id: DomainId, port: PortId) -> Result<f64, &'static str> {
    clock
        .domain(id)
        .and_then(|d| d.output(port))
        .and_then(Value::as_real)
        .ok_or("missing body")
}

impl LiftGroup {
    pub fn new(cohort: Cohort, at: Time, actions: usize) -> Self {
        Self {
            cohort,
            clock: Master::at(at),
            boards: BTreeMap::new(),
            leases: Arbiter::default(),
            remaining: actions,
        }
    }

    pub fn attach(&mut self, subject: Subject, board: Board) -> Result<(), &'static str> {
        if self.boards.len() >= 256
            || self.boards.contains_key(&subject)
            || !board.height_m.is_finite()
            || !board.speed_m_s.is_finite()
            || !board.mass_kg.is_finite()
            || board.mass_kg <= 0.0
        {
            return Err("invalid, duplicate or over-capacity board");
        }
        let id = self.clock.add(Box::new(Vertical::new(board)));
        self.boards.insert(subject, (id, board.mass_kg));
        Ok(())
    }

    pub fn cohort(&self) -> &Cohort {
        &self.cohort
    }

    pub fn now(&self) -> Time {
        self.clock.now()
    }

    pub fn advance_to(&mut self, at: Time) -> Result<u64, &'static str> {
        self.advance_recorded(at, |_| {})
    }

    /// Expiry can precede the next visible frame. Emit each disposition
    /// at its actual decision deadline even when multiple frames elapse.
    pub fn advance_recorded(
        &mut self, at: Time, mut emit: impl FnMut(Receipt),
    ) -> Result<u64, &'static str> {
        if at < self.now()
            || !(at - self.now()).is_multiple_of(MS)
            || (at - self.now()) / MS > 1_000_000 / self.boards.len().max(1) as u64
        {
            return Err("invalid board boundary");
        }
        let mut work = 0;
        while self.now() < at {
            let mut due = at;
            for member in self.cohort.live.values() {
                if let Some(r) = member.host.pending() {
                    if r.window.offline && at > r.window.apply_ns {
                        return Err("waiting for an offline board decision");
                    }
                    due = due.min(r.window.until_ns);
                }
            }
            let progress = self.clock.advance_to(due);
            work += u64::from(progress.work);
            if self.now() != due {
                return Err("board integration failed");
            }
            for receipt in self.expire(0)? {
                emit(receipt);
            }
        }
        Ok(work)
    }

    /// Elapsed time uses the common wall clock of the experiment. The host
    /// calls this at a wall deadline even if the simulation is paused.
    pub fn expire(&mut self, elapsed_ns: u64) -> Result<Vec<Receipt>, &'static str> {
        let now = self.now();
        let mut expired = Vec::new();
        let mut releases = Vec::new();
        for (&who, member) in &mut self.cohort.live {
            if let Some(receipt) = member.host.expire(now, elapsed_ns) {
                expired.push(receipt);
                if !member.host.active() {
                    releases.push((who, member.host.access().binding));
                }
            }
        }
        for (who, binding) in releases {
            self.clear(who, binding)?;
        }
        Ok(expired)
    }

    pub fn holding(&self, who: Subject) -> bool {
        self.leases
            .owner(channel(who))
            .is_some_and(|claim| claim.until_ns > self.now() && self.cohort.owns_claim(who, claim))
    }

    /// Owner-side measurement. The offer below exposes only authorized
    /// observations. A released board still follows the natural trajectory.
    pub fn measure(&self, who: Subject) -> Result<(Board, f64), &'static str> {
        let &(id, mass_kg) = self.boards.get(&who).ok_or("unknown board")?;
        Ok((
            Board {
                mass_kg,
                height_m: read(&self.clock, id, 1)?,
                speed_m_s: read(&self.clock, id, 2)?,
            },
            read(&self.clock, id, 3)?,
        ))
    }

    fn clear(&mut self, who: Subject, binding: u64) -> Result<(), &'static str> {
        if self
            .leases
            .owner(channel(who))
            .is_some_and(|c| c.binding == binding)
        {
            let id = self.boards[&who].0;
            self.clock
                .set_input(id, 0, Value::Real(0.))
                .map_err(|_| "could not release lift")?;
            self.leases.release(binding);
        }
        Ok(())
    }

    pub fn release(&mut self, who: Subject) -> Result<(), &'static str> {
        let host = self.cohort.host(who).ok_or("no active board")?;
        host.release(self.clock.now());
        let binding = host.access().binding;
        self.clear(who, binding)
    }

    /// The scene controls lateral position. Always sample the live vertical
    /// coordinate and remove an exiting hold before accepting another reply.
    pub fn update(
        &mut self,
        revisions: Revisions,
        area: Volume,
        mode: Selection,
        candidates: &[Candidate],
    ) -> Result<Vec<Change>, &'static str> {
        self.update_scoped(revisions, area, mode, candidates, None)
    }

    pub fn update_scoped(
        &mut self, revisions: Revisions, area: Volume, mode: Selection,
        candidates: &[Candidate], changed: Option<&BTreeSet<Subject>>,
    ) -> Result<Vec<Change>, &'static str> {
        if candidates.len() > 256 {
            return Err("board candidate capacity");
        }
        let mut live = candidates.to_vec();
        for c in &mut live {
            if self.boards.contains_key(&c.subject) {
                c.point_m[2] = self.measure(c.subject)?.0.height_m;
            }
        }
        let now = self.now();
        let changes = self.cohort.update_scoped(now, revisions, area, mode, &live, changed)?;
        for c in &changes {
            if !c.transient && c.transition == Transition::Exit {
                self.clear(
                    c.subject,
                    self.cohort.member_binding(c.subject, c.generation),
                )?;
            }
        }
        Ok(changes)
    }

    pub fn ask(
        &mut self,
        who: Subject,
        event: u64,
        window: Window,
    ) -> Result<(Request, Board), Reason> {
        let now = self.now();
        if window.observed_ns != now
            || !window.apply_ns.is_multiple_of(MS)
            || (!window.offline && !window.until_ns.is_multiple_of(MS))
        {
            return Err(Reason::Clock);
        }
        let (state, _) = self.measure(who).map_err(|_| Reason::Missing)?;
        let host = self.cohort.host(who).ok_or(Reason::Forbidden)?;
        if !host.access().rights.contains(Rights::READ) {
            return Err(Reason::Forbidden);
        }
        let mut observation = blake3::Hasher::new();
        observation.update(&now.to_le_bytes());
        observation.update(&state.mass_kg.to_le_bytes());
        observation.update(&state.height_m.to_le_bytes());
        observation.update(&state.speed_m_s.to_le_bytes());
        Ok((
            host.ask(
                event,
                *observation.finalize().as_bytes(),
                window,
                host.access(),
            )?,
            state,
        ))
    }

    pub fn answer(
        &mut self,
        who: Subject,
        sender: u128,
        reply: Reply,
        elapsed_ns: u64,
    ) -> Result<Receipt, Reason> {
        let &(id, _) = self.boards.get(&who).ok_or(Reason::Missing)?;
        let channel = channel(who);
        let now = self.now();
        let host = self.cohort.host(who).ok_or(Reason::Retired)?;
        let owner = host.access();
        let result = host.answer(reply, sender, owner, now, elapsed_ns, |choice| {
            let decision = match choice {
                Decision::Apply(Command::Lift {
                    newtons,
                    duration_ns,
                }) if duration_ns == 20 * MS => newtons,
                Decision::Apply(Command::Lift { .. }) => return Err(Reason::Duration),
                Decision::Release => {
                    self.clock
                        .set_input(id, 0, Value::Real(0.))
                        .map_err(|_| Reason::Rejected)?;
                    self.leases.release(owner.binding);
                    return Ok(Effect::default());
                }
                _ => return Err(Reason::Forbidden),
            };
            let claim = Claim {
                binding: owner.binding,
                generation: owner.membership,
                priority: 1,
                until_ns: now + 20 * MS,
                preemptible: true,
            };
            let mut leases = self.leases.clone();
            let mut left = self.remaining;
            let mut groups = [Group {
                claim,
                channels: vec![channel],
            }];
            // An unrelated lease was also admitted by this owner and is
            // retired synchronously by update or release, never by a sibling.
            let won = leases
                .resolve(
                    now,
                    |receiver, old| {
                        receiver != channel
                            || old.binding == owner.binding && old.generation == owner.membership
                    },
                    &mut groups,
                    &mut left,
                )
                .map_err(|_| Reason::Conflict)?;
            if won != [(owner.binding, true)] || leases.owner(channel) != Some(claim) {
                return Err(Reason::Busy);
            }
            let natural = read(&self.clock, id, 3).map_err(|_| Reason::Missing)?;
            self.clock
                .batch(&[lince_kernel::master::Input {
                    domain: id,
                    port: 0,
                    value: Value::Real(decision),
                }])
                .map_err(|_| Reason::Rejected)?;
            let effective = read(&self.clock, id, 3).map_err(|_| Reason::Missing)?;
            self.leases = leases;
            self.remaining = left;
            Ok(Effect {
                natural,
                effective,
                measurement: Some(effective),
                ..Effect::default()
            })
        });
        if !host.active() {
            self.clear(who, owner.binding)
                .map_err(|_| Reason::Rejected)?;
        }
        result
    }

    pub fn remaining(&self) -> usize {
        self.remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geist::learning::skills::{Call, Calls, Offer, Senses, Skill};

    fn member(id: u128, x: f64) -> Candidate {
        Candidate {
            subject: Subject { id, incarnation: 1 },
            point_m: [x, 0., 0.9],
            listed: true,
            excluded: id == 3,
            permission: Permission::Granted,
        }
    }

    fn field(x: f64) -> Volume {
        Volume {
            frame: Frame::new([x, 0.], 0.),
            z_m: 1.,
            half_m: [1.; 3],
            margin_m: 0.02,
        }
    }

    fn revision(geometry: u64) -> Revisions {
        Revisions {
            geometry,
            role: 1,
            permission: 1,
            filter: 1,
        }
    }

    fn hover(
        calls: &mut Calls,
        who: Subject,
        request: Request,
        board: Board,
    ) -> Result<Decision<Command>, &'static str> {
        let now = request.window.observed_ns;
        let offer = Offer {
            target: who.id.try_into().unwrap(),
            rights: request.offer,
            revision: request.ticket.membership,
            until_ns: now + SECOND,
        };
        let call = Call {
            skill: Skill::Hover,
            version: 1,
            target: offer.target,
            height_m: Some(1.),
        };
        let pending = calls.invoke(None, offer, &serde_json::to_vec(&call).unwrap(), now)?;
        calls
            .complete(pending.id, offer, now)?
            .propose(now, Senses::Board(board))
    }

    fn visit(reverse: bool) -> [Board; 3] {
        let access = Access {
            trial: 13,
            branch: 1,
            reset: 1,
            binding: 4,
            grant: 3,
            membership: 1,
            actor: 5,
            delegator: 12,
            reads: digest(b"board/v2:mass,height,speed"),
            rights: Rights::READ.with(Rights::LIFT),
        };
        let cohort = Cohort::new(access, Retention::RememberFor(SECOND)).unwrap();
        let mut owner = LiftGroup::new(cohort, 0, 4);
        let board = Board {
            mass_kg: 0.2,
            height_m: 0.9,
            speed_m_s: 0.,
        };
        let mut candidates = [member(1, -0.5), member(2, 0.5), member(3, 0.25)];
        let [a, b, excluded] = candidates.map(|c| c.subject);
        if reverse {
            candidates.reverse();
        }
        for c in candidates {
            owner.attach(c.subject, board).unwrap();
        }
        owner
            .update(revision(1), field(0.), Selection::Inside, &candidates)
            .unwrap();
        let mut calls = Calls::new(3);
        for c in candidates {
            let request = owner.ask(c.subject, 1, Window::local(0).unwrap());
            if c.subject == excluded {
                assert_eq!(request, Err(Reason::Forbidden));
                continue;
            }
            let (r, observation) = request.unwrap();
            let Decision::Apply(Command::Lift {
                newtons,
                duration_ns,
            }) = hover(&mut calls, c.subject, r, observation).unwrap()
            else {
                panic!("no lift")
            };
            // Two overlapping world-up fields share a bounded receiver.
            let weight = observation.mass_kg * 9.81;
            let mut effects = [
                (1, [0., 0., weight], 4.),
                (
                    2,
                    [
                        0.,
                        0.,
                        if field(0.2).inside(c.point_m, false) {
                            newtons - weight
                        } else {
                            0.
                        },
                    ],
                    4.,
                ),
            ];
            if reverse {
                effects.reverse();
            }
            let (_, force) = membership::combine(&mut effects, 4.).unwrap();
            let command = Command::Lift {
                newtons: force[2],
                duration_ns,
            };
            let receipt = owner
                .answer(
                    c.subject,
                    access.actor,
                    r.reply(Decision::Apply(command)),
                    0,
                )
                .unwrap();
            assert_eq!(receipt.measured, Some(newtons));
        }
        assert!(owner.holding(a) && owner.holding(b));
        assert_eq!(owner.remaining(), 2);
        owner.advance_to(10 * MS).unwrap();
        let halfway = owner.measure(a).unwrap();
        assert_eq!(halfway, owner.measure(b).unwrap());
        assert!(halfway.0.speed_m_s > 0. && halfway.1 > 0.);
        assert!(owner.measure(excluded).unwrap().0.speed_m_s < 0.);

        // The moving boundary cuts A's hold in half without undoing
        // velocity or affecting B. Changing a label is irrelevant.
        owner
            .update(revision(2), field(0.8), Selection::Inside, &candidates)
            .unwrap();
        assert_eq!(owner.measure(a).unwrap(), (halfway.0, 0.));
        assert!(!owner.holding(a) && owner.holding(b));
        let window = Window {
            observed_ns: owner.now(),
            apply_ns: owner.now(),
            until_ns: SECOND,
            wall_deadline_ns: SECOND,
            offline: false,
            release_on_miss: true,
        };
        let (old, _) = owner.ask(b, 2, window).unwrap();
        let delayed = old.reply(Decision::Apply(Command::Lift {
            newtons: 4.,
            duration_ns: 20 * MS,
        }));
        owner.advance_to(15 * MS).unwrap();
        let replacement = Subject {
            incarnation: b.incarnation + 1,
            ..b
        };
        owner
            .attach(
                replacement,
                Board {
                    mass_kg: 1.,
                    ..board
                },
            )
            .unwrap();
        candidates
            .iter_mut()
            .find(|c| c.subject == b)
            .unwrap()
            .subject = replacement;
        owner
            .update(revision(3), field(0.), Selection::Inside, &candidates)
            .unwrap();
        assert_eq!(owner.cohort().visits(a), Some(2));
        assert_eq!(owner.cohort().visits(b), None);
        assert_eq!(owner.cohort().visits(replacement), Some(1));
        assert_eq!(owner.cohort().first_visitor(), Some(a));
        assert_eq!(owner.measure(b).unwrap().1, 0.);
        let (fresh, heavier) = owner
            .ask(replacement, 1, Window::local(owner.now()).unwrap())
            .unwrap();
        assert_ne!(fresh.ticket.binding, old.ticket.binding);
        assert!(owner.answer(replacement, access.actor, delayed, 0).is_err());
        // The same controller is valid on the second board, but refuses its
        // heavier namesake. The old reply cannot steal this new ticket.
        assert_eq!(
            hover(&mut calls, replacement, fresh, heavier),
            Err("board outside hover envelope")
        );
        assert_eq!(
            owner
                .answer(replacement, access.actor, fresh.reply(Decision::Pass), 0)
                .unwrap()
                .reason,
            Reason::Passed
        );
        assert_eq!(owner.measure(replacement).unwrap().1, 0.);
        assert_eq!(owner.remaining(), 2);
        let result = [a, b, excluded].map(|id| owner.measure(id).unwrap().0);
        assert!(result[1].height_m > result[0].height_m && result[0].height_m > result[2].height_m);
        result
    }

    #[test]
    fn moving_field_reads_each_body_and_retires_its_incarnation() {
        assert_eq!(visit(false), visit(true));
    }
}
