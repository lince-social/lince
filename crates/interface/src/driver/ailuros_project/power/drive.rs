//! A named winding replaces a single stated constant load. Every run
//! recompiles the selected supply and return, retaining the dependencies
//! of that particular path, and keeps other simultaneous currents active.
pub(in crate::driver::ailuros_project) mod powered;
use super::super::{
    assembly::model,
    studies::{
        Field, Inputs, Key, Point,
        forms::{self, Study},
        jobs::Job,
    },
};
use super::{Castle, Session, Shared, compile_in, hole_of, selected_pin};
use lince_ailuros_project::{
    coupled::{Budget, Closure, Term},
    power::{self, Round},
};
use lince_content::{reactive::RtExt, rows::NodeIdx, world::World};
use lince_controls::look;
use lince_network_solver::motor::{Boundary, Drive, Reading, Wiring};
use serde::{Deserialize, Serialize};
use std::{rc::Rc, sync::Arc};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Site {
    slot: String,
    mm: [f64; 3],
}
impl Site {
    fn parse(s: &Session, text: &str) -> Result<Self, String> {
        let (slot, mm) = text
            .split_once(char::is_whitespace)
            .ok_or("Give the heat occurrence and x,y,z in assembly mm.")?;
        let slot=if let Some(index)=slot.strip_prefix('#'){
            let root=model::assembly(s.scene())?.ok_or("Choose an assembly occurrence.")?;
            let number=index.parse::<usize>().map_err(|_|"Choose #number or the saved occurrence ID.")?;
            model::members(s.scene(),root).into_iter().find(|m|m.number==number)
                .ok_or("No occurrence at that number.")?.slot.to_string()
        }else{slot.into()};
        let site = Self {
            slot,
            mm: forms::vector(mm)?,
        };
        site.member(s)?;
        Ok(site)
    }
    fn member(&self, s: &Session) -> Result<String, String> {
        let doc = s.scene();
        let root =
            model::assembly(doc)?.ok_or("Place the heat recipients in an assembly first.")?;
        let m = model::members(doc, root)
            .into_iter()
            .find(|m| m.slot.to_string() == self.slot)
            .ok_or_else(|| {
                format!(
                    "Choose the receiving assembly occurrence for {}.",
                    self.slot
                )
            })?;
        Ok(m.design)
    }
    fn text(&self) -> String {
        format!("{} {}", self.slot, forms::list(self.mm))
    }
    fn point(&self, site: &str, at_ns: u64, watts: f64) -> Point {
        Point {
            site: site.into(),
            occurrence: self.slot.clone(),
            at_ns,
            at_mm: self.mm,
            force_n: None,
            moment_nm: None,
            loss_w: Some(watts),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Selection {
    load: String,
    winding: [f64; 3],
    source: String,
    speed_rad_s: f64,
    threshold: f64,
    seconds: f64,
    winding_site: Site,
    loop_site: Site,
    reduced: bool,
}

#[derive(Clone)]
struct Path {
    drive: Drive,
    auxiliary: f64,
    segments: Vec<(String, f64)>,
    consumers: Vec<String>,
}
impl Selection {
    fn electrical(&self, s: &Session, inputs: &mut Inputs) -> Result<Path, String> {
        if self.source.trim().is_empty() || !self.speed_rad_s.is_finite()
            || !self.threshold.is_finite() || self.threshold < 0.
            || !(1e-9..=86400.).contains(&self.seconds)
        {
            return Err("Review the winding source, shaft speed, supply threshold and stand duration.".into());
        }
        let compiled = compile_in(s, &self.load)?;
        if !compiled.open.is_empty() {
            return Err(compiled.open.join("\n"));
        }
        if !compiled.elsewhere.is_empty() {
            return Err(format!(
                "The single-loop boundary cannot represent loads on other nodes · {}.",
                compiled.elsewhere.join(", ")
            ));
        }
        let trip = match power::trace(&compiled.load_at, &compiled.graph) {
            Round::Complete(t) => t,
            Round::Incomplete { missing } => {
                return Err(format!(
                    "Complete the supply and return at {}.",
                    hole_of(&missing)
                ));
            }
        };
        for p in compiled.inputs {
            inputs.add(s, &p)?
        }
        inputs.add(s, lince_ailuros_project::scene::PATH)?;
        for site in [&self.loop_site, &self.winding_site] {
            inputs.add(s, &site.member(s)?)?
        }
        let [ohm, ke, kt] = self.winding;
        let v = compiled.graph.source_volts;
        if ![ohm, ke, kt, trip.loop_ohms, v]
            .iter()
            .all(|x| x.is_finite() && *x > 0.)
            || (ke - kt).abs() > 1e-9 * ke.max(kt)
        {
            return Err("Use positive supply and resistances. The ideal SI winding requires equal back-EMF and torque constants.".into());
        }
        let auxiliary = compiled
            .graph
            .consumers
            .iter()
            .filter(|(at, _)| *at != &compiled.load_at)
            .map(|(_, load)| load.amps)
            .sum::<f64>();
        if !auxiliary.is_finite() || auxiliary < 0. {
            return Err("Check the simultaneous load currents.".into());
        }
        let segments = trip
            .supply
            .iter()
            .map(|s| ("supply", s))
            .chain(trip.returns.iter().map(|s| ("return", s)))
            .map(|(side, segment)| {
                (
                    format!(
                        "{side} {} · {} · {}",
                        hole_of(&segment.at),
                        segment.source.label(),
                        segment.revision.0
                    ),
                    segment.ohms,
                )
            })
            .collect();
        Ok(Path {
            drive: Drive {
                supply_volts: v,
                loop_ohms: trip.loop_ohms,
                winding_ohms: ohm,
                volts_per_radian_per_s: ke,
                newton_metres_per_amp: kt,
            },
            auxiliary,
            segments,
            consumers: compiled.simultaneous,
        })
    }
    fn losses(&self, t: u64, wire: f64, motor: f64) -> [Point; 2] {
        [
            self.loop_site.point("loop", t, wire),
            self.winding_site.point("winding", t, motor),
        ]
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultRow {
    summary: String,
    route: Vec<String>,
    waveform: Vec<(u64, f64, f64)>,
    warning: Option<String>,
    stand_j: f64,
    resolved: bool,
    budget: Budget,
}
impl ResultRow {
    fn trace(&self) -> String {
        let mut lines = vec![
            self.warning
                .as_deref()
                .unwrap_or("Rail meets the selected observer threshold.")
                .to_owned(),
            "time_ns,rail_V,winding_A".into(),
        ];
        lines.extend(self.waveform.iter().map(|(t, v, i)| format!("{t},{v},{i}")));
        lines.extend(self.route.iter().cloned());
        lines.join("\n")
    }
}

fn steady(c: &Selection, p: &Path) -> Result<(ResultRow, Vec<Point>), String> {
    let d = p.drive;
    let imposed = c.speed_rad_s;
    let r: Reading = if c.reduced {
        d.reduced(imposed)
            .and_then(|m| m.on_loaded_supply(d.supply_volts, d.loop_ohms, p.auxiliary))
    } else {
        d.on_loaded_stand(
            Wiring::bench(),
            Boundary::ImposedSpeed {
                radians_per_s: imposed,
            },
            p.auxiliary,
        )
        .and_then(|m| m.reading())
    }
    .map_err(|e| format!("Selected drive · {e:?}"))?;
    let current = r.amps + p.auxiliary;
    let aux_w = p.auxiliary * r.rail_volts;
    let absorbed = r.torque_nm * imposed;
    let tolerance = 0.001;
    if r.rail_volts < 0.
        || (r.mechanical_watts - absorbed).abs() > tolerance
        || r.residual_watts.abs() > tolerance
    {
        return Err(
            "The stand cannot settle this signed current, shaft work and supply within 1 mW."
                .into(),
        );
    }
    let t = (c.seconds * 1e9).round() as u64;
    let dt = t as f64 * 1e-9;
    let term = |name, power| Term::new(name, power * dt, 0.);
    let budget = Budget {
        boundary: format!("{} · supply to imposed shaft", c.load),
        interval_s: (0., dt),
        supplied: vec![term("external source", r.source_watts)],
        stored_change: vec![],
        work: vec![term("stand", absorbed), term("other consumers", aux_w)],
        losses: vec![term("loop", r.loop_watts), term("winding", r.winding_watts)],
        into_thermal: vec![],
        thermal_inputs: vec![],
        numerical_tolerance_j: tolerance * dt,
    };
    let checked = budget.check()?;
    if checked.closure != Closure::Numerical {
        return Err(checked.text());
    }
    let warning=(r.rail_volts<c.threshold).then(||format!("{} · rail {:.6} V below {} V · winding {:.6} A · shared source {current:.6} A · {} Ω loop · imposed shaft {imposed} rad/s.",c.load,r.rail_volts,c.threshold,r.amps,d.loop_ohms));
    let route = p
        .segments
        .iter()
        .map(|(location, r)| format!("{location} · {r} Ω · {:.6} W", r * current * current))
        .collect();
    let model = if c.reduced {
        "algebraic winding"
    } else {
        "shared DC group"
    };
    let stand_j = absorbed * dt;
    let summary = format!(
        "{} · {model} · {} · {} V through {} Ω · simultaneous {}\nShaft held at {imposed} rad/s · back EMF {:.5} V · {:.6} A winding · {current:.6} A total · rail {:.6} V\nSource {:.6} W · other loads {aux_w:.6} W · loop {:.6} W · winding {:.6} W · shaft {absorbed:.6} W · stand absorbed {stand_j:.6} J\n{} · {}\nHeat samples at {t} ns · startup and camera reliability unassessed.",
        c.load,
        c.source,
        d.supply_volts,
        d.loop_ohms,
        p.consumers.join(", "),
        r.back_emf_v,
        r.amps,
        r.rail_volts,
        r.source_watts,
        r.loop_watts,
        r.winding_watts,
        checked.text(),
        warning.as_deref().unwrap_or("observer available")
    );
    let waveform = vec![(0, r.rail_volts, r.amps), (t, r.rail_volts, r.amps)];
    let points = c
        .losses(t, r.loop_watts, r.winding_watts)
        .into_iter()
        .collect();
    Ok((
        ResultRow {
            summary,
            route,
            waveform,
            warning,
            stand_j,
            resolved: !c.reduced,
            budget,
        },
        points,
    ))
}

struct Stand;
impl Study<8> for Stand {
    type Config = Selection;
    type Output = ResultRow;
    const KIND: &'static str = "stand";
    const TITLE: &'static str = "Drive rail";
    fn parse(
        &self,
        shared: &Shared,
        [
            load,
            winding,
            source,
            speed,
            observer,
            winding_site,
            loop_site,
            mode,
        ]: [String; 8],
    ) -> Result<Selection, String> {
        let s = shared.session.borrow();
        let [threshold, seconds] = forms::vector(&observer)?;
        if threshold < 0. || !(1e-9..=86400.).contains(&seconds) || source.is_empty() {
            return Err("State a winding source, nonnegative observer threshold and duration from 1 ns to 24 h.".into());
        }
        let c = Selection {
            load,
            winding: forms::vector(&winding)?,
            source,
            speed_rad_s: forms::number(&speed)?,
            threshold,
            seconds,
            winding_site: Site::parse(&s, &winding_site)?,
            loop_site: Site::parse(&s, &loop_site)?,
            reduced: match mode.as_str() {
                "resolved" => false,
                "reduced" => true,
                _ => return Err("Choose resolved or reduced.".into()),
            },
        };
        c.electrical(&s, &mut Inputs::default())?;
        Ok(c)
    }
    fn fields(&self, c: &Selection) -> [String; 8] {
        [
            c.load.clone(),
            forms::list(c.winding),
            c.source.clone(),
            c.speed_rad_s.to_string(),
            forms::list([c.threshold, c.seconds]),
            c.winding_site.text(),
            c.loop_site.text(),
            if c.reduced { "reduced" } else { "resolved" }.into(),
        ]
    }
    fn prepare(&self, s: &Session, key: Key, c: Selection) -> Result<Job, String> {
        let mut inputs = key.inputs(s, [])?;
        let p = c.electrical(s, &mut inputs)?;
        Ok(Box::new(move || {
            let (row, points) = steady(&c, &p)?;
            key.produce(inputs, "shared-rail/1", row, points)
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Selection,
        f: &Field<ResultRow>,
        q: &str,
    ) -> Result<String, String> {
        Ok(match q {
            "trace" | "warning" => f.data.trace(),
            "heat" => f
                .points
                .iter()
                .map(|p| {
                    format!(
                        "stand {} {} {} · {} W at {} {:?} mm",
                        f.key.id,
                        p.site,
                        p.at_ns,
                        p.loss_w.unwrap_or_default(),
                        p.occurrence,
                        p.at_mm
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            "balance" => f.data.budget.check()?.text(),
            _ => f.data.summary.clone(),
        })
    }
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let f = forms::panel(
        w,
        section,
        view,
        Stand,
        &[
            "Select the stated load on the bench or sheet. Its whole round trip drives the chosen winding. Use a separate variant for each steady shaft speed.",
            "Choose each loss recipient by occurrence and point x,y,z in mm. The loop site receives the combined path heat. Inspect heat to copy the two distinct links into Heat network. Select the rail warning to see the waveform and path.",
        ],
        [
            ("Drive load", "", 100.),
            ("Winding Ω, V per rad/s, N·m/A", "1.8,0.02,0.02", 185.),
            ("Winding data source", "", 165.),
            ("Stand rad/s", "50", 96.),
            ("Observer V, held s", "4.65,1", 110.),
            ("Winding heat occurrence and mm", "", 205.),
            ("Loop heat occurrence and mm", "", 205.),
            ("Winding model", "resolved", 105.),
        ],
        "summary",
    );
    let row = look::wrap_row(w, f.section);
    let v = view.clone();
    look::button(w, row, "Use selected winding", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let Some(selected) = shared.selected() else {
            return v.say(w, "Select the winding pin or contact.");
        };
        let pin = selected_pin(&shared.session.borrow(), &selected.key);
        match pin {
            Ok(pin) => {
                w.set_field_text(f.entries[0], &pin.part);
            }
            Err(e) => v.say(w, e),
        }
    });
    let v = view.clone();
    look::bound_button(
        w,
        row,
        "Rail warning",
        move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::<str>::from("Rail warning");
            };
            let _ = w.get(shared.turn);
            let s = shared.session.borrow();
            let text = Key::new(Stand::KIND, forms::text(w, f.id).trim())
                .and_then(|k| k.result::<ResultRow>(&s))
                .ok()
                .and_then(|r| r.data.warning)
                .unwrap_or_else(|| "Inspect rail waveform".into());
            Arc::from(text)
        },
        move |w| {
            w.set_field_text(f.query, "trace");
        },
    );
    powered::controls(w,section,view);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_rail_carries_each_steady_loss_once_and_flags_the_trace() {
        let site = |id: &str| Site {
            slot: id.into(),
            mm: [1., 2., 3.],
        };
        let mut c = Selection {
            load: "M2".into(),
            winding: [1.8, 0.02, 0.02],
            speed_rad_s: 50.,
            source: "fixture".into(),
            threshold: 4.65,
            seconds: 1.,
            winding_site: site("rotor"),
            loop_site: site("lead"),
            reduced: false,
        };
        let mut p = Path {
            drive: Drive::default(),
            auxiliary: 0.,
            segments: vec![("wire".into(), 0.2)],
            consumers: vec!["M2".into()],
        };
        let (r, heat) = steady(&c, &p).unwrap();
        assert!(r.warning.is_some() && r.trace().contains("time_ns,rail_V,winding_A"));
        assert!((r.waveform[1].1 - 4.6).abs() < 0.001);
        assert!((r.stand_j - 2.).abs() < 0.001);
        assert_eq!(heat.len(), 2);
        for (point, slot, w) in [(&heat[0], "lead", 0.8), (&heat[1], "rotor", 7.2)] {
            assert_eq!(point.occurrence, slot);
            assert!((point.loss_w.unwrap() - w).abs() < 0.001)
        }
        c.speed_rad_s = 100.;
        let (r, _) = steady(&c, &p).unwrap();
        assert!(r.warning.is_none());
        assert!((r.stand_j - 3.).abs() < 0.001);
        // A half amp load shares the rail. Solving the winding equation
        // gives (5 - 2 - 0.2 × 0.5)/2 independent of its old rating.
        p.auxiliary = 0.5;
        for reduced in [false, true] {
            c.reduced = reduced;
            let (r, heat) = steady(&c, &p).unwrap();
            assert!((r.waveform[0].2 - 1.45).abs() < 1e-6);
            assert!((heat[0].loss_w.unwrap() - 0.7605).abs() < 1e-6);
            assert_eq!(r.budget.check().unwrap().closure, Closure::Numerical);
        }
    }
}
