//! The designer's timelines in the Inspector (Ailuros 12, **Give the designer timelines for boot,
//! sensing, communication, motion, idle and shutdown**).
//!
//! - `State phase` states one phase of `bench/power.json`'s timeline: its name, its kind (boot,
//!   sensing, communication, motion, idle or shutdown), its duration, how often it repeats in a
//!   cycle, the loads active and idle in it, and the parts that start together at its first
//!   instant. `Remove phase` takes one out.
//! - `State load range` declares a load's low and high factor; `State capacity range` the
//!   battery's usable energy from low to high; `State degraded pack` the fresh pack's internal
//!   resistance and what a degraded one keeps: its capacity, its open-circuit voltage and its
//!   internal resistance.
//! - `Report timeline`, at the typed ambient, solves every phase on the project's own network
//!   over every corner ([`lince_ailuros_project::power::timeline::report`]). `Timeline`,
//!   `Runtime` and `Dominant assumptions` show the peak current, the minimum rail, the energy per
//!   task, the runtime and what dominates them. The report names the inputs it read and says so
//!   when one has changed since.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::power::record;
use lince_ailuros_project::power::timeline::{self, Phase, PhaseKind, Report, parts_of};
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, ambient_of, circuit, done, field, number, paths, power_of, stage};

/// One project's last report, with what it read.
pub(crate) struct Reported {
    pub(crate) project: ProjectId,
    pub(crate) report: Report,
    /// The digest of each member the report read, by path.
    pub(crate) read: BTreeMap<String, String>,
}

#[derive(Default)]
struct Reports(RefCell<Vec<Reported>>);

fn reports(w: &mut World) -> Rc<Reports> {
    if let Some(r) = w.ext::<Reports>() {
        return r;
    }
    let r = Rc::new(Reports::default());
    w.set_ext(r.clone());
    r
}

/// The members a report reads: the power record, the bench and every board.
pub(in crate::driver::ailuros_project) fn inputs(session: &Session) -> Result<BTreeMap<String, String>, String> {
    let mut paths_read = vec![record::PATH.to_owned()];
    paths_read.extend(["bench/layout.json", "bench/contacts.csv"].map(str::to_owned));
    paths_read.extend(paths::boards_of(session)?.into_iter().map(|(path, _, _)| path));
    Ok(paths_read
        .into_iter()
        .filter_map(|path| {
            let staged = session.sources().get(&path)?;
            Some((path, staged.digest.clone()))
        })
        .collect())
}

/// `State phase`: the phase called `name`, a new revision of it when it exists.
#[allow(clippy::too_many_arguments)]
pub(crate) fn state_phase_in(
    session: &mut Session,
    name: &str,
    kind: &str,
    seconds: f64,
    repeats: u32,
    [active, idle, starts]: [&str; 3],
    source: &str,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let said = {
        let phase = Phase {
            name: name.to_owned(),
            kind: PhaseKind::parse(kind).map_err(|e| e.to_string())?,
            seconds,
            repeats,
            active: parts_of(active),
            idle: parts_of(idle),
            starts: parts_of(starts),
            source: source.to_owned(),
            revision: 0,
        };
        let p = power.state_phase(phase).map_err(|e| e.to_string())?;
        let list = |parts: &[String]| {
            if parts.is_empty() {
                "none".to_owned()
            } else {
                parts.join(", ")
            }
        };
        format!(
            "Phase {} stated ({}, {} s ×{}, revision {}): active {}; idle {}; starting together \
             {}.",
            p.name,
            p.kind.label(),
            p.seconds,
            p.repeats,
            p.revision,
            list(&p.active),
            list(&p.idle),
            list(&p.starts)
        )
    };
    stage(session, record::PATH, power.bytes().map_err(|e| e.to_string())?, "State phase")?;
    Ok(said)
}

/// `Remove phase`.
pub(crate) fn remove_phase_in(session: &mut Session, name: &str) -> Result<String, String> {
    let mut power = power_of(session)?;
    let gone = power.remove_phase(name).map_err(|e| e.to_string())?;
    stage(session, record::PATH, power.bytes().map_err(|e| e.to_string())?, "Remove phase")?;
    Ok(format!("Phase {} removed from the timeline.", gone.name))
}

/// `State load range`: `part`'s draws from `low` to `high` times their stated values.
pub(crate) fn state_load_range_in(
    session: &mut Session,
    part: &str,
    low: f64,
    high: f64,
    source: &str,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let said = {
        let r = power
            .state_load_range(part, low, high, source)
            .map_err(|e| e.to_string())?;
        format!(
            "Range of {} stated: ×{} to ×{} of its stated draws ({}, revision {}).",
            r.part, r.low, r.high, r.source, r.revision
        )
    };
    stage(session, record::PATH, power.bytes().map_err(|e| e.to_string())?, "State load range")?;
    Ok(said)
}

/// `State capacity range`: the battery's usable energy from `low_wh` to `high_wh`.
pub(crate) fn state_capacity_range_in(
    session: &mut Session,
    low_wh: f64,
    high_wh: f64,
    source: &str,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let said = {
        let c = power
            .state_capacity_range(low_wh, high_wh, source)
            .map_err(|e| e.to_string())?;
        format!(
            "Usable energy stated: {} Wh to {} Wh ({}, revision {}).",
            c.low_wh, c.high_wh, c.source, c.revision
        )
    };
    let bytes = power.bytes().map_err(|e| e.to_string())?;
    stage(session, record::PATH, bytes, "State capacity range")?;
    Ok(said)
}

/// `State degraded pack`: the fresh pack's internal resistance, and the capacity in percent, the
/// open-circuit voltage and the internal resistance of a degraded one.
pub(crate) fn state_degraded_pack_in(
    session: &mut Session,
    fresh_ohms: f64,
    capacity_percent: f64,
    volts: f64,
    ohms: f64,
    source: &str,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let said = {
        let p = power
            .state_degraded_pack(fresh_ohms, capacity_percent / 100.0, volts, ohms, source)
            .map_err(|e| e.to_string())?;
        format!(
            "Degraded pack stated (revision {}): {}% of its capacity, {} V open circuit, {} Ω \
             against {} Ω fresh ({}).",
            p.revision,
            p.capacity_factor * 100.0,
            p.volts,
            p.ohms,
            p.fresh_ohms,
            p.source
        )
    };
    let bytes = power.bytes().map_err(|e| e.to_string())?;
    stage(session, record::PATH, bytes, "State degraded pack")?;
    Ok(said)
}

/// `Report timeline`: the timeline solved on the project's network at `ambient_c` °C.
pub(crate) fn report_in(session: &Session, ambient_c: Option<f64>) -> Result<Report, String> {
    let power = power_of(session)?;
    let bench = circuit::bench(session)?;
    let boards = paths::boards_of(session)?;
    let boards = paths::inputs(&boards);
    timeline::report(
        session.project(),
        bench.as_ref().map(|(layout, contacts)| (layout, contacts)),
        &boards,
        &power,
        ambient_c,
    )
    .map_err(|e| e.to_string())
}

/// What a kept report says through `line`, or that an input changed since it was made.
fn kept_line(session: &Session, kept: &Reported, line: fn(&Report) -> String) -> String {
    let now = inputs(session).unwrap_or_default();
    let changed: Vec<&String> = kept
        .read
        .keys()
        .chain(now.keys())
        .filter(|path| kept.read.get(*path) != now.get(*path))
        .collect();
    if changed.is_empty() {
        return line(&kept.report);
    }
    let mut changed: Vec<&str> = changed.into_iter().map(String::as_str).collect();
    changed.sort_unstable();
    changed.dedup();
    format!(
        "stale: {} changed since the report · press Report timeline again",
        changed.join(", ")
    )
}

/// The timeline's controls and answers, mounted in the Power group under the account.
pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, ambient: NodeIdx) {
    // One phase.
    let row = look::wrap_row(w, section);
    let phase_fields = [
        ("Phase", "", 90.),
        ("Phase kind (boot, sensing, communication, motion, idle, shutdown)", "", 110.),
        ("Duration (s)", "", 60.),
        ("Repeats per cycle", "1", 50.),
        ("Active loads", "", 110.),
        ("Idle loads", "", 110.),
        ("Starting together", "", 110.),
        ("Phase source", "", 160.),
    ]
    .map(|(name, initial, width)| field(w, row, name, initial, width));
    {
        let v = view.clone();
        look::button(w, row, "State phase", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [name, kind, seconds, repeats, active, idle, starts, source] =
                phase_fields.map(|f| look::field_text(w, f));
            let said = number(&seconds, "Duration (s)").and_then(|seconds| {
                let repeats = repeats
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("Repeats per cycle: {repeats:?} is not a count"))?;
                state_phase_in(
                    &mut shared.session.borrow_mut(),
                    &name,
                    &kind,
                    seconds,
                    repeats,
                    [&active, &idle, &starts],
                    &source,
                )
            });
            done(w, &v, &shared, said);
        });
    }
    {
        let v = view.clone();
        let name = phase_fields[0];
        look::button(w, row, "Remove phase", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let name = look::field_text(w, name);
            let said = remove_phase_in(&mut shared.session.borrow_mut(), &name);
            done(w, &v, &shared, said);
        });
    }

    // A load's range.
    let row = look::wrap_row(w, section);
    let range_fields = [
        ("Ranged load", "", 60.),
        ("Low (×)", "", 50.),
        ("High (×)", "", 50.),
        ("Range source", "", 160.),
    ]
    .map(|(name, initial, width)| field(w, row, name, initial, width));
    {
        let v = view.clone();
        look::button(w, row, "State load range", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [part, low, high, source] = range_fields.map(|f| look::field_text(w, f));
            let said = number(&low, "Low (×)")
                .and_then(|low| Ok((low, number(&high, "High (×)")?)))
                .and_then(|(low, high)| {
                    state_load_range_in(&mut shared.session.borrow_mut(), &part, low, high, &source)
                });
            done(w, &v, &shared, said);
        });
    }

    // The battery's capacity range.
    let row = look::wrap_row(w, section);
    let capacity_fields = [
        ("Capacity low (Wh)", "", 60.),
        ("Capacity high (Wh)", "", 60.),
        ("Capacity source", "", 160.),
    ]
    .map(|(name, initial, width)| field(w, row, name, initial, width));
    {
        let v = view.clone();
        look::button(w, row, "State capacity range", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [low, high, source] = capacity_fields.map(|f| look::field_text(w, f));
            let said = number(&low, "Capacity low (Wh)")
                .and_then(|low| Ok((low, number(&high, "Capacity high (Wh)")?)))
                .and_then(|(low, high)| {
                    state_capacity_range_in(&mut shared.session.borrow_mut(), low, high, &source)
                });
            done(w, &v, &shared, said);
        });
    }

    // The pack fresh and degraded.
    let row = look::wrap_row(w, section);
    let pack_fields = [
        ("Fresh internal resistance (Ω)", "", 60.),
        ("Degraded capacity (%)", "", 50.),
        ("Degraded open circuit (V)", "", 50.),
        ("Degraded internal resistance (Ω)", "", 60.),
        ("Pack source", "", 160.),
    ]
    .map(|(name, initial, width)| field(w, row, name, initial, width));
    {
        let v = view.clone();
        look::button(w, row, "State degraded pack", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let [fresh, kept, volts, ohms, source] = pack_fields.map(|f| look::field_text(w, f));
            let said = (|| {
                let fresh = number(&fresh, "Fresh internal resistance (Ω)")?;
                let kept = number(&kept, "Degraded capacity (%)")?;
                let volts = number(&volts, "Degraded open circuit (V)")?;
                let ohms = number(&ohms, "Degraded internal resistance (Ω)")?;
                state_degraded_pack_in(
                    &mut shared.session.borrow_mut(),
                    fresh,
                    kept,
                    volts,
                    ohms,
                    &source,
                )
            })();
            done(w, &v, &shared, said);
        });
    }

    // The report.
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Report timeline", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let reports = reports(w);
            let said = ambient_of(&look::field_text(w, ambient)).and_then(|t| {
                let session = shared.session.borrow();
                let report = report_in(&session, t)?;
                let read = inputs(&session)?;
                let said = format!("Timeline reported: {}", report.runtime_line());
                let mut all = reports.0.borrow_mut();
                all.retain(|r| r.project != shared.project);
                all.push(Reported {
                    project: shared.project.clone(),
                    report,
                    read,
                });
                Ok(said)
            });
            done(w, &v, &shared, said);
        });
    }
    let answer = |w: &mut World, name: &str, line: fn(&Report) -> String| {
        let v = view.clone();
        look::status(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let reports = reports(w);
            let all = reports.0.borrow();
            match all.iter().find(|r| r.project == shared.project) {
                Some(kept) => Arc::from(kept_line(&shared.session.borrow(), kept, line)),
                None => Arc::from("no timeline reported · state its phases and press Report timeline"),
            }
        });
    };
    answer(w, "Timeline", Report::timeline_line);
    answer(w, "Runtime", Report::runtime_line);
    answer(w, "Dominant assumptions", Report::dominant_line);
}

#[cfg(test)]
mod tests {
    use super::super::{
        selected_pin, set_conductor_in, set_contact, set_load_draws_in, set_source_limits_in,
        state_load, state_source,
    };
    use super::*;
    use lince_ailuros_project::bench::{JumperDoc, LayoutDoc};
    use lince_ailuros_project::objects::ObjectKey;
    use lince_ailuros_project::power::record::{Figure, PowerRecord, SourceKind, Stated};
    use lince_ailuros_project::power::timeline::{Corner, Outcome};
    use lince_ailuros_project::session::Seed;

    /// The battery J1 has its positive lead in A1 (strip 1) and its return in A6 (strip 6); W1
    /// joins strip 1 to strip 3 and W2 strip 5 to strip 6; U1 sits in C3 and C5, U3 in D3 and D5.
    const CONTACTS: &str = "part,pin,socket\nJ1,1,A1\nJ1,2,A6\nW1,1,B1\nW1,2,B3\nU1,1,C3\n\
                            U1,2,C5\nW2,1,B5\nW2,2,B6\nU3,1,D3\nU3,2,D5\n";

    fn project() -> Session {
        let (mut session, _) = Session::new_project("Head", Seed::Experiment).expect("a project");
        let mut layout = LayoutDoc::strips("power", 6, "ABCDE", 2_540_000).unwrap();
        for (id, part) in [(1, "W1"), (2, "W2")] {
            let jumper = JumperDoc {
                part: part.to_owned(),
                bends: Vec::new(),
                rgb: [200, 0, 0],
            };
            layout.define_jumper(id, jumper).unwrap();
        }
        let source = lince_ailuros_package::Role::Source;
        session
            .stage_source("bench/layout.json", layout.write().unwrap(), source)
            .unwrap();
        session
            .stage_source("bench/contacts.csv", CONTACTS.as_bytes().to_vec(), source)
            .unwrap();
        session
    }

    fn contact(hole: &str) -> ObjectKey {
        ObjectKey::Contact {
            hole: hole.to_owned(),
        }
    }

    fn figure(value: f64) -> Option<Figure> {
        Some(Figure::new(value, (Stated::Measured, "bench meter"), None))
    }

    fn near(found: f64, expected: f64) -> bool {
        (found - expected).abs() <= 1e-9 * expected.abs().max(1.0)
    }

    /// The bench by Kirchhoff's laws: the pack's open-circuit `e` behind `ri`, then 8 × 10 mΩ
    /// shared by both loads (A1, B1, W1, B3 out; B5, W2, B6, A6 back) and 2 × 10 mΩ of each
    /// load's own (C3, C5 for U1; D3, D5 for U3). With U1 drawing `i1` and U3 `i3`: the source's
    /// current, the power at its terminals and the voltage across U1 and U3.
    fn bench(e: f64, ri: f64, i1: f64, i3: f64) -> (f64, f64, f64, f64) {
        let i = i1 + i3;
        let shared = e - (ri + 0.08) * i;
        (i, e * i - ri * i * i, shared - 0.02 * i1, shared - 0.02 * i3)
    }

    /// The timeline of [`PHASES`] by hand at U1's factor `f`.
    struct Hand {
        lowest: f64,
        energy: [f64; 6],
        once: (f64, f64),
        cycle: (f64, f64),
    }

    impl Hand {
        fn new(e: f64, ri: f64, f: f64) -> Hand {
            // (U1, U3) while the phase lasts, (U1, U3) at its start, seconds, once.
            let phases = [
                ((0.5 * f, 0.2), Some((1.2 * f, 0.5)), 2.0, true),
                ((0.01 * f, 0.2), None, 10.0, false),
                ((0.5 * f, 0.2), None, 5.0, false),
                ((0.5 * f, 0.002), Some((1.2 * f, 0.002)), 4.0, false),
                ((0.01 * f, 0.002), None, 41.0, false),
                ((0.01 * f, 0.002), None, 1.0, true),
            ];
            let mut hand = Hand {
                lowest: f64::INFINITY,
                energy: [0.0; 6],
                once: (0.0, 0.0),
                cycle: (0.0, 0.0),
            };
            for (k, ((i1, i3), start, seconds, once)) in phases.into_iter().enumerate() {
                let (_, w, v1, v3) = bench(e, ri, i1, i3);
                hand.lowest = hand.lowest.min(v1).min(v3);
                if let Some((s1, s3)) = start {
                    let (_, _, v1, v3) = bench(e, ri, s1, s3);
                    hand.lowest = hand.lowest.min(v1).min(v3);
                }
                hand.energy[k] = w * seconds;
                let sum = if once { &mut hand.once } else { &mut hand.cycle };
                sum.0 += w * seconds;
                sum.1 += seconds;
            }
            hand
        }

        fn runtime(&self, usable: f64) -> f64 {
            self.once.1 + (usable - self.once.0) * self.cycle.1 / self.cycle.0
        }
    }

    const PHASES: [(&str, &str, f64, &str, &str, &str); 6] = [
        ("boot", "boot", 2.0, "U1, U3", "", "U1, U3"),
        ("sensing", "sensing", 10.0, "U3", "U1", ""),
        ("radio", "communication", 5.0, "U1, U3", "", ""),
        ("drive", "motion", 4.0, "U1", "U3", "U1"),
        ("rest", "idle", 41.0, "", "U1, U3", ""),
        ("shutdown", "shutdown", 1.0, "", "U1, U3", ""),
    ];

    /// 12, "Give the designer timelines for boot, sensing, communication, motion, idle and
    /// shutdown. Report peak current, minimum rail voltage, energy per task and estimated runtime
    /// over declared load and capacity ranges. Include simultaneous starts and a degraded pack.
    /// Show which assumptions dominate the result."
    ///
    /// The builder's route, control by control: State removable battery, measured contacts and
    /// jumpers, State load at the selected contacts C3 and D3, Set measured load draws, Set
    /// measured source limits, State phase for each of the six kinds, Report timeline (which
    /// waits for U3's idle draw), the idle draw stated, State load range, State capacity range,
    /// State degraded pack, Report timeline, Remove phase.
    ///
    /// Every answer is worked by hand with Kirchhoff's laws ([`bench`], [`Hand`]): U1 and U3
    /// start together at boot, 1.2 + 0.5 = 1.7 A, leaving U1 5 − 0.18·1.7 − 0.02·1.2 = 4.670 V on
    /// the fresh pack (0.1 Ω); with U1 at ×1.2 on the degraded pack (4.8 V, 0.3 Ω) the start is
    /// 1.44 + 0.5 = 1.94 A and U1 sees 4.8 − 0.38·1.94 − 0.02·1.44 = 4.034 V, below its 4.5 V.
    /// The runtime is boot and shutdown once, then the four repeating phases at their mean power.
    #[test]
    fn give_the_designer_timelines_over_declared_ranges_with_simultaneous_starts_and_a_degraded_pack()
     {
        let mut session = project();
        state_source(&mut session, SourceKind::Battery, "J1.1", "J1.2", 5.0, "pack label")
            .unwrap();
        for hole in ["A1", "B1", "B3", "C3", "C5", "B5", "B6", "A6", "D3", "D5"] {
            set_contact(&mut session, hole, 0.01, Stated::Measured, "four-wire meter").unwrap();
        }
        for part in ["W1", "W2"] {
            set_conductor_in(&mut session, part, None, 0.01, (Stated::Measured, "meter"))
                .unwrap();
        }
        let u1 = selected_pin(&session, &contact("C3")).unwrap();
        state_load(&mut session, u1, "U1.2", 0.5, Some(4.5), "trial limit").unwrap();
        let u3 = selected_pin(&session, &contact("D3")).unwrap();
        state_load(&mut session, u3, "U3.2", 0.2, None, "datasheet").unwrap();
        set_load_draws_in(&mut session, "U1", figure(0.01), figure(1.2)).unwrap();
        set_load_draws_in(&mut session, "U3", None, figure(0.5)).unwrap();
        set_source_limits_in(&mut session, figure(1.8), None).unwrap();

        // Refusals: an unknown kind, a load nobody stated, a boot that repeats, no phase.
        let nap = state_phase_in(&mut session, "nap", "nap", 1.0, 1, ["U1", "", ""], "plan");
        assert!(nap.unwrap_err().contains("no phase kind"));
        let ghost = state_phase_in(&mut session, "x", "idle", 1.0, 1, ["U9", "", ""], "plan");
        assert!(ghost.unwrap_err().contains("U9 is no stated load"));
        let twice = state_phase_in(&mut session, "b", "boot", 1.0, 2, ["U1", "", ""], "plan");
        assert!(twice.unwrap_err().contains("boot and shutdown run once"));
        assert!(report_in(&session, None).unwrap_err().contains("the timeline has no phase"));

        for (name, kind, seconds, active, idle, starts) in PHASES {
            let said = state_phase_in(
                &mut session,
                name,
                kind,
                seconds,
                1,
                [active, idle, starts],
                "head duty plan",
            )
            .unwrap();
            assert!(said.starts_with(&format!("Phase {name} stated ({kind}")), "{said}");
        }

        // U3's idle draw is unknown: every total that needs it waits for it.
        let r = report_in(&session, None).unwrap();
        let line = r.timeline_line();
        assert!(line.contains("U3's idle draw (drive)"), "{line}");
        assert!(line.contains("peak current unknown: waits for"), "{line}");
        let runtime = r.runtime_line();
        assert!(
            runtime.contains("runtime unknown: the battery's usable energy is unknown"),
            "{runtime}"
        );
        set_load_draws_in(&mut session, "U3", figure(0.002), None).unwrap();

        // The declared ranges and the degraded pack, each refused out of its bounds.
        let refused = state_load_range_in(&mut session, "U1", 1.1, 1.2, "estimate");
        assert!(refused.unwrap_err().contains("not a range around its stated draws"));
        state_load_range_in(&mut session, "U1", 0.8, 1.2, "motor datasheet spread").unwrap();
        state_capacity_range_in(&mut session, 8.0, 10.0, "pack datasheet, cold to warm").unwrap();
        let refused = state_degraded_pack_in(&mut session, 0.1, 80.0, 4.8, 0.05, "aged cell");
        assert!(refused.unwrap_err().contains("at least a fresh pack's internal resistance"));
        state_degraded_pack_in(&mut session, 0.1, 80.0, 4.8, 0.3, "aged cell, 300 cycles")
            .unwrap();

        let r = report_in(&session, None).unwrap();
        assert_eq!(r.scenarios.len(), 6, "low, nominal and high loads, fresh and degraded");
        assert!(r.missing.is_empty(), "all six kinds are stated");

        // The nominal timeline, fresh pack, phase by phase.
        let nominal = Hand::new(5.0, 0.1, 1.0);
        let Outcome::Run(run) = &r.scenario(Corner::Nominal, false).unwrap().outcome else {
            panic!("the nominal corner runs: {:?}", r.scenarios[0].outcome);
        };
        for (k, phase) in run.phases.iter().enumerate() {
            assert!(near(phase.energy_j, nominal.energy[k]), "{} {}", phase.name, phase.energy_j);
        }
        let boot = &run.phases[0];
        assert!(near(boot.start.as_ref().unwrap().source_amps, 1.7));
        assert!(near(boot.steady.source_amps, 0.7));
        assert!(near(run.peak_a, 1.7) && run.peak_at == "the start of boot");
        let (lowest, at) = run.lowest.clone().unwrap();
        assert!(near(lowest, 4.67) && near(lowest, nominal.lowest));
        assert_eq!(at, "U1 at the start of boot");
        assert!(run.breaches.is_empty(), "{:?}", run.breaches);
        assert!(near(run.cycle_s, 60.0) && near(run.once_s, 3.0));

        // Over every corner, in the report's order: loads nominal, ×0.8, ×1.2; fresh, degraded.
        let corners = [
            Hand::new(5.0, 0.1, 1.0),
            Hand::new(5.0, 0.1, 0.8),
            Hand::new(5.0, 0.1, 1.2),
            Hand::new(4.8, 0.3, 1.0),
            Hand::new(4.8, 0.3, 0.8),
            Hand::new(4.8, 0.3, 1.2),
        ];
        let [least, most] = r.peak().unwrap();
        assert!(near(least.0, 1.46) && near(most.0, 1.94), "{least:?} {most:?}");
        let [low, high] = r.lowest().unwrap();
        assert!(near(low.0, 4.034) && near(low.0, corners[5].lowest), "{low:?}");
        assert_eq!(low.1, "high loads, degraded pack, U1 at the start of boot");
        let best = corners.iter().map(|h| h.lowest).fold(f64::NEG_INFINITY, f64::max);
        assert!(near(high.0, best));
        for (k, (name, least, most)) in r.energy_per_task().unwrap().into_iter().enumerate() {
            let hand_least = corners.iter().map(|h| h.energy[k]).fold(f64::INFINITY, f64::min);
            let hand_most = corners.iter().map(|h| h.energy[k]).fold(f64::NEG_INFINITY, f64::max);
            assert_eq!(name, PHASES[k].0);
            assert!(near(least, hand_least) && near(most, hand_most), "{name}");
        }
        // Shortest: high loads, degraded pack keeping 80 % of 8 Wh. Longest: low loads, 10 Wh.
        let [short, long] = r.runtime().unwrap();
        assert!(near(short.0, corners[5].runtime(0.8 * 8.0 * 3600.0)), "{short:?}");
        assert!(near(long.0, corners[1].runtime(10.0 * 3600.0)), "{long:?}");
        assert!(short.1.starts_with("high loads, degraded pack, 6.4000 Wh"), "{}", short.1);
        assert!(r.runtime_line().contains("a degraded pack keeps 80%"));
        // The high, degraded corner breaches U1's least rail and the pack's 1.8 A at boot.
        let line = r.timeline_line();
        assert!(line.contains("high loads, degraded pack, the start of boot: U1 rail"), "{line}");
        assert!(line.contains("removable battery J1 current: 1.9400 A against at most 1.8 A"));

        // What dominates: each assumption alone between its ends, at 9 Wh and nominal loads.
        let mid = 9.0 * 3600.0;
        let u1 = (corners[1].runtime(mid) - corners[2].runtime(mid)).abs();
        let capacity = (nominal.runtime(8.0 * 3600.0) - nominal.runtime(10.0 * 3600.0)).abs();
        let pack = (nominal.runtime(mid) - corners[3].runtime(0.8 * mid)).abs();
        assert!(u1 > capacity && capacity > pack, "{u1} {capacity} {pack}");
        let order: Vec<&str> = r.dominant.iter().map(|s| s.what.as_str()).collect();
        assert!(order[0].starts_with("U1 draws ×0.8 to ×1.2"), "{order:?}");
        assert!(order[1].starts_with("usable energy 8 Wh to 10 Wh"), "{order:?}");
        assert!(order[2].starts_with("degraded pack: 80% of its capacity"), "{order:?}");
        for (swing, hand) in r.dominant.iter().zip([u1, capacity, pack]) {
            assert!(near(swing.runtime_s.unwrap(), hand), "{swing:?} {hand}");
        }
        // U1's start peak moves from 0.96 A to 1.44 A beside U3's 0.5 A.
        assert!(near(r.dominant[0].peak_a.unwrap(), (1.2 - 0.8) * 1.2));
        let line = r.dominant_line();
        assert!(line.starts_with("1. U1 draws ×0.8 to ×1.2 (motor datasheet spread) moves"));
        assert!(line.contains("U3: no range is declared"), "{line}");

        // Kept with the project: the timeline reads back whole.
        let kept = PowerRecord::read(session.bytes_of(record::PATH)).unwrap();
        let names: Vec<&str> = kept.timeline.phases.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, PHASES.map(|p| p.0));
        assert_eq!(kept.phase("drive").unwrap().starts, ["U1"]);
        assert_eq!(kept.timeline.range_of("U1").unwrap().high, 1.2);
        assert_eq!(kept.timeline.pack.as_ref().unwrap().capacity_factor, 0.8);
        assert_eq!(kept.timeline.capacity.as_ref().unwrap().low_wh, 8.0);

        // A changed input makes the kept report stale until it is reported again.
        let reported = Reported {
            project: session.project().clone(),
            read: inputs(&session).unwrap(),
            report: r,
        };
        assert!(!kept_line(&session, &reported, Report::runtime_line).starts_with("stale"));
        remove_phase_in(&mut session, "rest").unwrap();
        let stale = kept_line(&session, &reported, Report::runtime_line);
        assert!(stale.starts_with("stale: bench/power.json changed"), "{stale}");
    }
}
