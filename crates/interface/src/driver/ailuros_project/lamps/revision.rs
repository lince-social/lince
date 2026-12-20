//! Review timing on a new sheet, board or strip without mutating the running
//! room. Re-read the inputs on acceptance. The room clock can advance during
//! review, so the phase passed to a replacement is the phase at acceptance.
use super::super::Castle;
use super::{
    Behavior, Circuit, Comparison, Fork, Lamps, Level, SENSE, Shared, rounded_half, sheet::Source,
    strip_fork,
};
use lince_ailuros_project::{
    RevisionId,
    session::{Session, sha256_hex},
};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_specimen::properties::library::{Library, PATH};
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

pub(super) fn inputs(base: Circuit, source: Option<&Source>, fork: Option<&Fork>) -> String {
    let circuit = fork.map_or(base, |f| f.circuit);
    let origin = fork.map_or("the room's definition", |f| f.revision.as_str());
    let mut text = format!(
        "R1 {} Ω, C1 {} µF, R2 {} Ω from {origin}",
        circuit.r1_ohms,
        circuit.c1_farads * 1e6,
        circuit.r2_ohms
    );
    if let Some(s) = source {
        text.push_str(&format!(
            " · electrical inputs {} · {}",
            s.topology,
            s.provenance()
        ));
    }
    // Include the exact units, strip dimensions and operating point. Equal
    // ohms at different temperatures do not imply interchangeable evidence.
    let bytes = serde_json::to_vec(&(
        "lamp-edges/2",
        circuit,
        fork,
        super::COMPARE_EDGES,
        super::COMPARE_TOLERANCE_NS,
    ))
    .expect("finite lamp inputs serialize");
    text.push_str(&format!(" · timing inputs {}", sha256_hex(&bytes)));
    text
}

#[derive(Clone, PartialEq)]
struct Target {
    source: Source,
    forks: Vec<Option<Fork>>,
}

impl Target {
    fn active(lamps: &Lamps) -> Result<Self, String> {
        Ok(Self {
            source: lamps.source.clone().ok_or("Bind the lamp sheet first")?,
            forks: lamps.lamps.iter().map(|l| l.fork.clone()).collect(),
        })
    }

    fn resolve(&self, session: &Session) -> Result<Self, String> {
        let source = Source::read(session, &self.source.reference, self.source.which)?;
        if source.path != self.source.path
            || source.supply != self.source.supply
            || source.led != self.source.led
            || source.timing != self.source.timing
        {
            return Err(
                "The supply, light or timing terminal changed identity. Bind the new circuit explicitly."
                    .into(),
            );
        }
        let mut forks = self.forks.clone();
        let mut library = None;
        for fork in forks.iter_mut().flatten() {
            if let Some(strip) = fork.strip {
                if library.is_none() {
                    library = Some(Library::read_or_empty(session.bytes_of(PATH))?);
                }
                *fork = strip_fork(
                    library.as_ref().unwrap(),
                    &fork.revision,
                    strip,
                    source.circuit,
                )?;
            } else {
                fork.circuit = Circuit {
                    r1_ohms: fork.circuit.r1_ohms,
                    ..source.circuit
                };
                super::checkpoint::check_half(fork.circuit.half_ns())?;
                if fork.revision.starts_with("typed R1 ") {
                    fork.half_ns = rounded_half(&fork.circuit);
                }
            }
        }
        Ok(Self { source, forks })
    }

    fn key(&self, index: Option<usize>) -> String {
        inputs(
            self.source.circuit,
            Some(&self.source),
            index.and_then(|i| self.forks[i].as_ref()),
        )
    }
}

pub(super) fn current_strips(session: &Session, lamps: &Lamps) -> Result<(), String> {
    let mut library = None;
    for (index, lamp) in lamps.lamps.iter().enumerate() {
        let Some(fork) = lamp.fork.as_ref() else {
            continue;
        };
        let Some(strip) = fork.strip else { continue };
        if library.is_none() {
            library = Some(Library::read_or_empty(session.bytes_of(PATH))?);
        }
        let now = strip_fork(
            library.as_ref().unwrap(),
            &fork.revision,
            strip,
            lamps.circuit,
        )?;
        if fork.material_digest != now.material_digest
            || fork.circuit != now.circuit
            || fork.range_c != now.range_c
        {
            return Err(format!(
                "Copy {} uses an earlier strip revision. Review circuit revision first.",
                index + 1
            ));
        }
    }
    Ok(())
}

pub(super) struct Review {
    placements: Vec<String>,
    before: Target,
    next: Target,
    trials: BTreeMap<String, Comparison>,
    repeated: usize,
    retained: usize,
}

impl Review {
    fn compare(lamps: &Lamps, next: Target) -> Result<Self, String> {
        lamps.refuse_without_solver()?;
        let before = Target::active(lamps)?;
        if before.forks.len() != next.forks.len() {
            return Err("The room changed".into());
        }
        let mut trials = BTreeMap::new();
        let mut repeated = 0;
        let mut retained = 0;
        let prior: BTreeMap<_, _> = lamps
            .proposal
            .iter()
            .chain(lamps.lamps.iter().filter_map(|l| l.comparison.as_ref()))
            .filter(|comparison| lamps.fresh().is_ok() && comparison.accepted && comparison.passed)
            .map(|c| (c.inputs.as_str(), c))
            .collect();
        for index in std::iter::once(None).chain((0..next.forks.len()).map(Some)) {
            let key = next.key(index);
            if trials.contains_key(&key) {
                continue;
            }
            let fork = index.and_then(|i| next.forks[i].as_ref());
            let circuit = fork.map_or(next.source.circuit, |f| f.circuit);
            let half = fork.map_or_else(|| rounded_half(&circuit), |f| f.half_ns);
            let trial = if let Some(&previous) = prior.get(key.as_str()) {
                previous.review()?;
                if previous.timer_ns[0] != half {
                    return Err("The saved timer is inconsistent".into());
                }
                retained += 1;
                previous.clone()
            } else {
                repeated += 1;
                Comparison::measure(circuit, half, key.clone())?
            };
            trials.insert(key, trial);
        }
        Ok(Self {
            placements: Vec::new(),
            before,
            next,
            trials,
            repeated,
            retained,
        })
    }

    fn report(&self) -> String {
        let mut lines = vec![format!(
            "{} · {} repeated · {} retained · sheet {} · {}",
            if self.trials.values().all(|t| t.passed) {
                "passed"
            } else {
                "failed"
            },
            self.repeated,
            self.retained,
            self.next.source.digest,
            self.next.source.provenance()
        )];
        for index in std::iter::once(None).chain(
            (0..self.next.forks.len())
                .filter(|&i| self.next.forks[i].is_some())
                .map(Some),
        ) {
            let trial = &self.trials[&self.next.key(index)];
            let scope = index.map_or_else(|| "room".to_owned(), |i| format!("copy {}", i + 1));
            let part = index
                .and_then(|i| self.next.forks[i].as_ref())
                .map_or("sheet", |f| f.revision.as_str());
            lines.push(format!(
                "{scope} · {part} · period {:.3} ms · {}",
                trial.timer_ns[1] as f64 / 1e6,
                trial.summary()
            ));
        }
        lines.join(" | ")
    }

    pub(super) fn adopt(self, lamps: &mut Lamps, at: u64) -> Result<String, String> {
        if Target::active(lamps)? != self.before {
            return Err("The running copies changed. Review the revision again.".into());
        }
        if self.trials.values().any(|t| !t.passed) {
            return Err("The comparison failed. All copies keep their previous revision.".into());
        }
        let accepted = |i: Option<usize>| {
            let mut comparison = self.trials[&self.next.key(i)].clone();
            comparison.accepted = true;
            comparison
        };
        lamps.advance(at)?;
        // Prepare every replacement first. A failed translation cannot
        // change a single circuit or retire a pending timer.
        let mut prepared = Vec::new();
        for (i, fork) in self.next.forks.iter().enumerate() {
            let comparison = accepted(Some(i));
            let changed = lamps.inputs(i) != comparison.inputs;
            let circuit = fork
                .as_ref()
                .map_or(self.next.source.circuit, |f| f.circuit);
            let rebuilt = if circuit != lamps.circuit_of(i)
                && let Behavior::Detailed { group, trigger, .. } = &lamps.lamps[i].behavior
            {
                let sense = group
                    .volts(SENSE)
                    .map_err(|e| format!("Capacitor unavailable · {e:?}"))?;
                let (group, trigger) =
                    circuit.group(sense, trigger.output() == Some(Level::High), 13 + i as u64)?;
                Some(Behavior::Detailed {
                    group: Box::new(group),
                    trigger: Box::new(trigger),
                    origin_ns: at,
                })
            } else {
                None
            };
            prepared.push((changed, comparison, rebuilt));
        }
        lamps.proposal = Some(accepted(None));
        lamps.circuit = self.next.source.circuit;
        lamps.source = Some(self.next.source.clone());
        lamps.guard = Default::default();
        let physical = lamps.physical();
        lamps.half_ns = rounded_half(&lamps.circuit);
        let mut expired = 0;
        for (i, (changed, comparison, rebuilt)) in prepared.into_iter().enumerate() {
            let lamp = &mut lamps.lamps[i];
            if changed {
                lamp.previous = if self.before.source == self.next.source {
                    Some(Box::new((lamp.fork.take(), lamp.comparison.take())))
                } else {
                    None
                };
                lamp.fork = self.next.forks[i].clone();
                if let Some(replacement) = rebuilt {
                    lamp.behavior = replacement;
                }
                let revision = lamp
                    .fork
                    .as_ref()
                    .map_or("the room's definition", |f| f.revision.as_str());
                lamps.accounting.expire(
                    &Lamps::object(i),
                    &RevisionId(revision.into()),
                    format!(
                        "Review the cycle energy for the new timing inputs {}",
                        comparison.digest
                    ),
                );
                expired += 1;
            }
            lamp.comparison = Some(comparison);
            if physical { lamp.replay = None; }
            lamp.assumed = false;
        }
        Ok(format!(
            "Accepted circuit revision · {} repeated · {} retained · {expired} energy estimate(s) need recheck · pending edges preserved",
            self.repeated, self.retained
        ))
    }
}

fn placements(shared: &Shared) -> Vec<String> {
    shared
        .work
        .room
        .borrow()
        .placements
        .iter()
        .map(|p| p.to_text())
        .collect()
}

pub(super) fn review_saved(
    lamps: &mut Lamps,
    session: &Session,
    placements: Vec<String>,
) -> Result<(), String> {
    let mut review = Review::compare(lamps, Target::active(lamps)?.resolve(session)?)?;
    review.placements = placements;
    lamps.review = Some(review);
    Ok(())
}

pub(super) fn preview(
    w: &mut World,
    shared: &Rc<Shared>,
    replace: Option<(usize, Fork)>,
) -> Result<String, String> {
    let text = {
        let mut lamps = shared.work.lamps.borrow_mut();
        let mut target = Target::active(&lamps)?;
        target.source.which = w.get(shared.work.experiment.which());
        if let Some((index, fork)) = replace {
            *target
                .forks
                .get_mut(index)
                .ok_or("Choose a room placement")? = Some(fork);
        }
        let mut pending = Review::compare(&lamps, target.resolve(&shared.session.borrow())?)?;
        pending.placements = placements(shared);
        let text = pending.report();
        lamps.review = Some(pending);
        format!("Running room kept · {text}")
    };
    shared.changed(w);
    Ok(text)
}

fn apply(w: &mut World, shared: &Rc<Shared>) -> Result<String, String> {
    let said = {
        let mut room = shared.work.lamps.borrow_mut();
        let review = room.review.take().ok_or("Review circuit revision first")?;
        if review.placements != placements(shared) {
            return Err("A placement changed after review. Compare again.".into());
        }
        review.next.source.check_choice(w.get(shared.work.experiment.which()))?;
        if review.next.resolve(&shared.session.borrow())? != review.next {
            return Err("The sheet, board or strip changed after review. Compare again.".into());
        }
        review.adopt(&mut room, super::now(shared))?
    };
    shared
        .work
        .detail
        .restored_basis(shared.work.lamps.borrow().timing_basis());
    super::run(w, shared);
    Ok(said)
}

pub(super) fn controls(w: &mut World, section: NodeIdx, v: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    for label in [
        "Review circuit revision",
        "Accept circuit revision",
        "Discard circuit review",
    ] {
        let view = v.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = view.shared(w) else { return };
            let said = match label {
                "Review circuit revision" => preview(w, &shared, None),
                "Accept circuit revision" => apply(w, &shared),
                _ => {
                    shared.work.lamps.borrow_mut().review = None;
                    Ok("Running room kept".to_owned())
                }
            };
            shared.changed(w);
            view.say(
                w,
                said.unwrap_or_else(|why| format!("{label} refused · {why}")),
            );
        });
    }
    let view = v.clone();
    super::super::value(w, section, "Circuit revision review", move |w| {
        let Some(shared) = view.shared(w) else {
            return Arc::from("No project");
        };
        let _ = w.get(shared.turn);
        let lamps = shared.work.lamps.borrow();
        let choice = w.get(shared.work.experiment.which());
        if let Some(review) = &lamps.review {
            if let Err(why) = review.next.source.check_choice(choice) {
                return Arc::from(format!("Review suspended · {why}"));
            }
            return Arc::from(review.report());
        }
        match lamps.source.as_ref() {
            None => Arc::from("Bind the lamp sheet first"),
            Some(s) => {
                let session = shared.session.borrow();
                match s.check_choice(choice)
                    .and_then(|_| lamps.fresh())
                    .and_then(|_| s.current(&session))
                    .and_then(|_| current_strips(&session, &lamps))
                {
                    Ok(()) => Arc::from(format!("Current · {}", s.provenance())),
                    Err(why) => Arc::from(format!(
                        "Previous room kept · {why} · Review circuit revision"
                    )),
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::{board::Board, typed_fork};
    use super::*;
    use crate::driver::experiment::selected::Terminal;

    fn room() -> Lamps {
        let pin = |s: &str| Terminal {
            path: "/".into(),
            symbol: s.into(),
            pin: "1".into(),
        };
        let mut room = Lamps::new(Circuit::BLINK);
        room.source = Some(Source {
            path: "electronics/a.kicad_sch".into(),
            digest: "first".into(),
            topology: "pins".into(),
            which: lince_ailuros_project::bench::Which::AsDrawn,
            contacts: None,
            board: None,
            reference: "RET".into(),
            circuit: Circuit::BLINK,
            components: ["V1", "R1", "C1", "R2", "D1", "U1"].map(str::to_owned),
            terminals: ["VCC", "RET", "SENSE", "Q", "ANODE"].map(str::to_owned),
            supply: [pin("V1"), Terminal { pin: "2".into(), ..pin("V1") }],
            led: pin("D1"),
            timing: pin("R1"),
        });
        room.propose().unwrap();
        room.accept_proposal().unwrap();
        room.add_timed(0);
        room.add_timed(0);
        room
    }
    #[test]
    fn review_of_a_board_repeats_each_distinct_trial_once_and_only_commits_on_accept() {
        let mut lamps = room();
        let baseline = lamps.basis_at(Some(1));
        let mut target = Target::active(&lamps).unwrap();
        target.forks[0] = Some(typed_fork("144269.504 Ω", Circuit::BLINK).unwrap());
        let change = Review::compare(&lamps, target).unwrap();
        assert_eq!((change.repeated, change.retained), (1, 1));
        assert_eq!(lamps.half_of(0), 500_000_000);
        change.adopt(&mut lamps, 120_000_000).unwrap();
        assert_eq!(lamps.half_of(0), 1_000_000_000);
        assert_ne!(lamps.basis_at(Some(0)), baseline);
        assert_eq!(lamps.basis_at(Some(1)), baseline);
        assert_eq!(lamps.due(0), Some(500_000_000));
        assert_eq!(lamps.accounting().counted().len(), 1);
        let mut target = Target::active(&lamps).unwrap();
        target.source.digest = "moved on sheet".into();
        let moved = Review::compare(&lamps, target.clone()).unwrap();
        assert_eq!((moved.repeated, moved.retained), (0, 2));
        target.source.board = Some(Board {
            path: "electronics/a.kicad_pcb".into(),
            digest: "new".into(),
            pads: 14,
            open: 5,
        });
        let board = Review::compare(&lamps, target).unwrap();
        assert_eq!((board.repeated, board.retained), (2, 0));
        assert!(board.report().contains("ideal connections only"));
        board.adopt(&mut lamps, 550_000_000).unwrap();
        assert_eq!(lamps.due(0), Some(1_500_000_000));
        assert_eq!(lamps.due(1), Some(1_000_000_000));
        assert_eq!((lamps.solvers(), lamps.live_timers()), (0, 2));
        assert!(lamps.accounting().counted().is_empty());
        assert!(moved.adopt(&mut lamps, 560_000_000).is_err());
        assert_ne!(lamps.basis_at(Some(1)), baseline);
    }
    #[test]
    fn rejected_proposal_does_not_change_schedules_or_counted_energy() {
        let mut lamps = room();
        let mut target = Target::active(&lamps).unwrap();
        target.source.circuit.r1_ohms *= 1.0008;
        let review = Review::compare(&lamps, target).unwrap();
        assert!(review.report().starts_with("failed"));
        assert!(review.adopt(&mut lamps, 20).is_err());
        assert_eq!(lamps.accounting().counted().len(), 2);
        assert_eq!(lamps.nominal(), Circuit::BLINK);
        assert_eq!(lamps.due(0), Some(500_000_000));
    }
}
