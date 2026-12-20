//! Bind one complete sheet, including its battery, to a room definition.
//! The analytic phase map only applies to the five-node circuit whose
//! topology, polarity and component equations are checked here. Pin names,
//! designators, part order and the numbering assigned by the solver can vary.
use super::super::Castle;
use super::{Circuit, LOWER, Lamps, RAIL, Shared};
use crate::driver::experiment::{checked::Checked, selected::Sheet};
use lince_ailuros_project::{bench::Which, session::Session};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_mixed_signal::trigger::{self, Input};
use lince_network_solver::{Element, Model};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    pub path: String,
    pub digest: String,
    /// Terminal identities and model inputs, independent of drawing coordinates.
    pub topology: String,
    pub which: Which,
    pub(super) contacts: Option<String>,
    pub(super) board: Option<super::board::Board>,
    pub reference: String,
    pub circuit: Circuit,
    pub components: [String; 6],
    pub terminals: [String; 5],
    /// Source-positive terminal followed by its return, in electrical order.
    pub supply: [crate::driver::experiment::selected::Terminal; 2],
    pub led: crate::driver::experiment::selected::Terminal,
    pub timing: crate::driver::experiment::selected::Terminal,
}

fn one<'a>(
    parts: &[&'a Element],
    description: &str,
    predicate: impl Fn(&Element) -> bool,
) -> Result<&'a Element, String> {
    let mut found = parts.iter().copied().filter(|e| predicate(e));
    match (found.next(), found.next()) {
        (Some(e), None) => Ok(e),
        (None, _) => Err(format!("Missing {description} on the lamp circuit")),
        _ => Err(format!("More than one {description} on the lamp circuit")),
    }
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 8. * f64::EPSILON * b.abs()
}

impl Source {
    pub(crate) fn read(session: &Session, reference: &str, which: Which) -> Result<Self, String> {
        let drawn = Sheet::of(session)?;
        let reference = reference.trim();
        // Resolve the selected pin before dropping the drawn net names.
        let ret = drawn.resolve(reference)?;
        let (sheet, contacts) = if which == Which::AsWired {
            let (wired, digest) = super::contacts::wired(session, drawn)?;
            (wired, Some(digest))
        } else {
            (drawn, None)
        };
        let mut checked = Checked::at(&sheet, &ret, None)?;
        let models = crate::driver::experiment::view::live::switching_models(session, &sheet, &mut checked)?;
        if let Some(part) = checked.unsupported.first() {
            return Err(part.line(&sheet));
        }
        let [trigger] = checked.triggers.as_slice() else {
            return Err("Choose a circuit with one continuous inverting Schmitt trigger".into());
        };
        let mut expected = trigger::blink(Input::Continuous);
        if same(expected.rising_volts, trigger.spec.rising_volts)
            && same(expected.falling_volts, trigger.spec.falling_volts)
        {
            expected.rising_volts = trigger.spec.rising_volts;
            expected.falling_volts = trigger.spec.falling_volts;
        }
        if trigger.spec != expected || trigger.ret != 0 {
            return Err("The phase map requires an inverting, initially high 5 V Schmitt trigger referenced to its return".into());
        }
        let parts: Vec<_> = checked
            .elements
            .iter()
            .filter(|e| e.id != trigger.drive && e.id != trigger.mirror)
            .collect();
        if !checked.excluded.is_empty() || parts.len() != 5 || checked.elements.len() != 7 {
            return Err("The light phase map needs only the source, feedback resistor, capacitor, series resistor, LED and trigger. Remove other loads or run the whole circuit in detail.".into());
        }
        let (q, sense, supply) = (trigger.output, trigger.sense, trigger.supply);
        let battery = one(&parts, "5 V battery between supply and return", |e| {
            e.a == supply && e.b == 0 && matches!(e.model,Model::Voltage{volts} if volts==RAIL)
        })?;
        let cap = one(&parts, "sense capacitor charged to 5/3 V", |e| {
            e.a == sense
                && e.b == 0
                && matches!(e.model,Model::Capacitor{initial_volts,..} if same(initial_volts,LOWER))
        })?;
        let Model::Capacitor { farads, .. } = cap.model else {
            unreachable!()
        };
        let led = one(
            &parts,
            "10 mA at 2 V indicator with cathode at return",
            |e| {
                e.b == 0
                    && matches!(e.model,Model::Diode{saturation_amps,thermal_volts} if same(saturation_amps,0.01/20_f64.exp_m1())&&same(thermal_volts,trigger::LED_THERMAL_VOLTS))
            },
        )?;
        let nodes = [supply, 0, sense, q, led.a];
        if BTreeSet::from(nodes).len() != 5 || checked.map.nodes().count() != 5 {
            return Err("The lamp must have five distinct, connected nets".into());
        }
        let resistor = |to, name| {
            let part = one(&parts, name, |e| {
                ((e.a == to && e.b == q) || (e.a == q && e.b == to))
                    && matches!(e.model,Model::Resistor{ohms} if ohms>0.&&ohms.is_finite())
            })?;
            let Model::Resistor { ohms } = part.model else {
                unreachable!()
            };
            Ok::<_, String>((part, ohms))
        };
        let (feedback, r1_ohms) = resistor(sense, "feedback resistor from Q to SENSE")?;
        let (series, r2_ohms) = resistor(led.a, "series resistor from Q to the LED anode")?;
        let Model::Diode {
            saturation_amps,
            thermal_volts,
        } = led.model
        else {
            unreachable!()
        };
        let threshold = thermal_volts * (trigger::LIT_AMPS / saturation_amps).ln_1p();
        if RAIL <= threshold + trigger::LIT_AMPS * r2_ohms {
            return Err(
                "LED current on the high rail would not light the indicator above 5 mA".into(),
            );
        }
        let circuit = Circuit {
            r1_ohms,
            r2_ohms,
            c1_farads: farads,
        };
        if !(1e6..=60e9).contains(&circuit.half_ns()) {
            return Err(
                "The rounded room timer supports half-periods from 1 ms through 60 s".into(),
            );
        }
        let part = |e: &Element| {
            checked
                .map
                .part_of(e.id)
                .map(|p| p.reference.clone())
                .ok_or_else(|| "Missing part identity".to_string())
        };
        let components = [
            part(battery)?,
            part(feedback)?,
            part(cap)?,
            part(series)?,
            part(led)?,
            trigger.occurrence.clone(),
        ];
        let pin = |e: &Element, node| {
            checked.map.part_of(e.id)
                .and_then(|p| p.terminals.iter().find(|t| checked.map.node_of(t) == Some(node)))
                .cloned()
                .ok_or("Missing lamp terminal on the selected net")
        };
        let supply = [pin(battery, supply)?, pin(battery, 0)?];
        let led = pin(led, led.a)?;
        let timing = pin(feedback, sense)?;
        let terminals = nodes.map(|node| checked.map.at(&sheet, node));
        let groups = nodes.map(|node| checked.map.terminals_on(node));
        let board = if which == Which::AsWired {
            None
        } else {
            super::board::Board::read(session, &groups)?
        };
        // The five groups are equivalent to the routed graph only after
        // every pad has been found and every net checked for shorts and opens.
        if which == Which::AsRouted && board.as_ref().is_none_or(|b| b.open != 0) {
            return Err("As routed needs the lamp board with all five nets connected".into());
        }
        let topology = lince_ailuros_project::session::sha256_hex(
            &serde_json::to_vec(&(
                ("ailuros.blink/3", which, &contacts, models),
                &sheet.path,
                &groups,
                checked.model_inputs(),
                &checked.limits,
                &checked.tolerances,
                &components,
                &led,
                &timing,
                &supply,
                RAIL,
                LOWER,
                super::UPPER,
                trigger::LIT_AMPS,
                saturation_amps,
                thermal_volts,
            ))
            .map_err(|e| e.to_string())?,
        );
        Ok(Self {
            path: sheet.path,
            digest: sheet.digest,
            topology,
            which,
            contacts,
            board,
            reference: reference.into(),
            circuit,
            components,
            terminals,
            supply,
            led,
            timing,
        })
    }

    pub(super) fn current(&self, session: &Session) -> Result<Circuit, String> {
        let now = Self::read(session, &self.reference, self.which)?;
        if now != *self {
            return Err("The saved room belongs to another circuit revision. Review the new sheet and rebind before resuming.".into());
        }
        Ok(now.circuit)
    }

    pub(super) fn check_choice(&self, choice: Which) -> Result<(), String> {
        if choice != self.which {
            return Err(format!("{choice} requires its own comparison. The lamp uses {}. Bind sheet light or Review circuit revision.", self.which));
        }
        Ok(())
    }

    pub(super) fn provenance(&self) -> String {
        if let Some(contacts) = &self.contacts {
            return format!("As wired · contacts {contacts} · ideal conductors");
        }
        let path = self.board.as_ref().map_or_else(
            || "ideal sheet connections".into(),
            |board| format!("{} · board {} · {}", board.path, board.digest, board.mode()),
        );
        format!("{} · {path}", self.which)
    }

    fn describe(&self) -> String {
        let [supply, feedback, storage, series, led, driver] = &self.components;
        let c = self.circuit;
        format!(
            "{} · sheet {} · {supply} 5 V · {feedback} {} Ω · {storage} {:.6} µF · {series} {} Ω · {led} above 5 mA · {driver} continuous · period {:.3} ms · {}",
            self.path,
            self.digest,
            c.r1_ohms,
            c.c1_farads * 1e6,
            c.r2_ohms,
            c.half_ns() * 2e-6,
            format!("{} · {}", self.terminals.join(" | "), self.provenance())
        )
    }
}

fn bind(shared: &Shared, which: Which, reference: &str, led: &str, supply: &str) -> Result<String, String> {
    if shared.work.lamps.borrow().len() != 0 || !shared.work.room.borrow().placements.is_empty() {
        return Err("This room already has placements. Keep their circuit or review a new revision for a selected copy.".into());
    }
    let source = Source::select(&shared.session.borrow(), which, reference, led, supply)?;
    let mut lamps = Lamps::new(source.circuit);
    lamps.lens = shared.work.lamps.borrow().lens.clone();
    let shown = source.describe();
    lamps.source = Some(source);
    *shared.work.lamps.borrow_mut() = lamps;
    shared.work.room.borrow_mut().timed = false;
    shared.work.detail.restore_room(false);
    Ok(format!("Workspace light bound to {shown}"))
}

pub(crate) fn current(w: &mut World, shared: &Shared) -> Result<(), String> {
    let lamps = shared.work.lamps.borrow();
    let choice = w.get(shared.work.experiment.which());
    if let Some(source) = &lamps.source {
        source.check_choice(choice)?;
        lamps.fresh()?;
        source.current(&shared.session.borrow())?;
    } else if choice != Which::AsDrawn {
        return Err(format!("Bind sheet light to compare the lamp {choice}"));
    }
    Ok(())
}

fn change_period(
    shared: &Shared,
    which: Which,
    reference: &str,
    entry: &str,
) -> Result<lince_ailuros_project::session::Edit, String> {
    use crate::driver::experiment::selected::{part_value_edit, typed_part_value};
    let session = shared.session.borrow();
    let source = Source::read(&session, reference, which)?;
    let reference = &source.components[1];
    let (ohms, unit, value) = typed_part_value(&session, reference, entry)?;
    let next = Circuit {
        r1_ohms: ohms,
        ..source.circuit
    };
    if unit != "Ω" || !(1e6..=60e9).contains(&next.half_ns()) {
        return Err("Choose a timing resistance giving a half-period between 1 ms and 60 s".into());
    }
    part_value_edit(&session, reference, &value)
}

pub(crate) fn controls(w: &mut World, section: NodeIdx, v: &Rc<Castle>) {
    super::revision::controls(w, section, v);
    let row = look::wrap_row(w, section);
    super::super::caption(w, row, "Lamp return");
    let ret = look::input(
        w,
        row,
        lince_content::style::LayoutStyle::default().w(lince_content::style::Sizing::Fixed(120.)),
        "Lamp return",
        "RET",
        96,
    );
    let input = |w: &mut World, title: &str| {
        super::super::caption(w, row, title);
        look::input(w, row, lince_content::style::LayoutStyle::default().w(lince_content::style::Sizing::Fixed(110.)),title,"",96)
    };
    let led = input(w, "Lamp circuit LED");
    let supply = input(w, "Lamp supply");
    super::super::caption(w, section, "Choose the LED anode and positive supply by reference or pin, such as D1.1 and V1.1. Blank fields use the only matching circuit on this sheet.");
    let view = v.clone();
    look::button(w, row, "Bind sheet light", move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open or start a project first.");
        };
        let said = bind(&shared, w.get(shared.work.experiment.which()), &look::field_text(w, ret), &look::field_text(w, led), &look::field_text(w, supply))
            .unwrap_or_else(|e| format!("Could not bind the sheet · {e}"));
        shared.changed(w);
        view.say(w, said)
    });
    let view = v.clone();
    super::super::caption(w, row, "Sheet timing resistance");
    let resistance = look::input(
        w,
        row,
        lince_content::style::LayoutStyle::default().w(lince_content::style::Sizing::Fixed(146.)),
        "Sheet timing resistance",
        "72134.752 Ω",
        64,
    );
    look::button(w, row, "Change timing resistor", move |w| {
        let Some(s) = view.shared(w) else { return };
        let ret = look::field_text(w, ret);
        let edit = match change_period(&s, w.get(s.work.experiment.which()), &ret, &look::field_text(w, resistance)) {
            Ok(e) => e,
            Err(why) => return view.say(w, why),
        };
        let before = s.session.borrow().generation();
        super::super::apply_edit(w, &view, &s, "Change timing resistor", edit);
        if s.session.borrow().generation() != before {
            if s.work.lamps.borrow().len() == 0 {
                match bind(&s, w.get(s.work.experiment.which()), &ret, &look::field_text(w, led), &look::field_text(w, supply)) {
                    Ok(said) => view.say(w, said),
                    Err(why) => view.say(w, why),
                }
            } else {
                view.say(w,"Timing part edited on the sheet. The previous room has its original timing. Review the circuit revision before continuing.");
            }
            s.changed(w);
        }
    });
    for (label, accept) in [("Compare sheet light", false), ("Accept sheet timer", true)] {
        let view = v.clone();
        look::button(w, row, label, move |w| {
            let Some(s) = view.shared(w) else { return };
            let result = current(w, &s).and_then(|()| {
                let mut lamps = s.work.lamps.borrow_mut();
                if lamps.source.is_none() {
                    return Err("Bind sheet light first".into());
                }
                if accept {
                    lamps.accept_proposal()
                } else {
                    lamps.propose()
                }
            });
            s.changed(w);
            view.say(
                w,
                result.unwrap_or_else(|e| format!("{label} refused · {e}")),
            )
        });
    }
    let view = v.clone();
    super::super::value(w, section, "Sheet timer comparison", move |w| {
        let Some(s) = view.shared(w) else {
            return Arc::from("No project");
        };
        let _ = w.get(s.turn);
        let lamps = s.work.lamps.borrow();
        let Some(trial) = lamps.proposal.as_ref() else {
            return Arc::from("No comparison for this light");
        };
        let prefix = if current(w, &s).is_ok() { "" } else { "stale · " };
        Arc::from(format!("{prefix}{}", trial.summary()))
    });
    let view = v.clone();
    super::super::value(w, section, "Light source", move |w| {
        let Some(shared) = view.shared(w) else {
            return Arc::from("No project");
        };
        let _ = w.get(shared.turn);
        let lamps = shared.work.lamps.borrow();
        let Some(source) = lamps.source.as_ref() else {
            return Arc::from(
                "Example lamp · use Bind sheet light for a circuit drawn on the sheet",
            );
        };
        let which = super::acted_on(&shared)
            .filter(|&i| i < lamps.len())
            .map_or_else(|| "Room".to_owned(), |i| format!("Copy {}", i + 1));
        Arc::from(format!(
            "{which} · original circuit · {}",
            source.describe()
        ))
    });
}
