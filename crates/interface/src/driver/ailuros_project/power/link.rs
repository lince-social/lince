//! One experiment and its real electrical endpoints. Ideal lines are explicit.
use super::super::studies::{
    Field, Key,
    forms::{self, Study},
    jobs::Job,
};
use super::*;
use lince_ailuros_project::power::link::{self, Driver, Fast, Input, Line, PairLimits, Report};
use lince_ecad::kicad::finished::Finished;
use std::collections::BTreeSet;

const VERSION: &str = "ailuros.signal-link/1";
type Values = [String; 13];
struct Inspector;

fn maybe(s: &str) -> Result<Option<f64>, String> {
    if s.trim().is_empty() || s == "?" {
        Ok(None)
    } else {
        forms::number(s).map(Some)
    }
}
fn spec(values: &Values) -> Result<(Line, Option<f64>), String> {
    let [
        experiment,
        link,
        source,
        levels,
        loads,
        extra,
        drive,
        budget,
        flight,
        model,
        reference,
        fast,
        pair,
    ] = values;
    if experiment.is_empty()
        || experiment.contains(['/', '\\'])
        || experiment.contains("..")
        || link.is_empty()
    {
        return Err("Choose a saved experiment and its timed link".into());
    }
    let [vol_v, voh_v, sink_ma, delay_ns] = forms::vector(levels)?;
    let driver = Driver {
        pin: source.clone(),
        vol_v,
        voh_v,
        sink_ma,
        delay_ns,
        source_ohms: maybe(drive)?,
    };
    let inputs = loads
        .split(';')
        .map(|s| {
            let (pin, params) = s
                .split_once('=')
                .ok_or("Give each receiver as REF.pin=VIL,VIH,pF")?;
            let [vil_v, vih_v, pf] = forms::vector(params)?;
            Ok(Input {
                pin: pin.trim().into(),
                vil_v,
                vih_v,
                pf,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let extra_pull_ohms = if extra.is_empty() {
        vec![]
    } else {
        extra
            .split(',')
            .map(forms::positive)
            .collect::<Result<_, _>>()?
    };
    let fast = if !fast.is_empty() {
        let parts = fast.split(',').map(str::trim).collect::<Vec<_>>();
        let [target, tolerance, termination, gamma] = parts.as_slice() else {
            return Err("Give target Ω, tolerance Ω, AC load Ω or ?, maximum |Γ|".into());
        };
        let pair = if pair.is_empty() {
            None
        } else {
            let (net, values) = pair
                .split_once('=')
                .ok_or("Give partner=gap mm,min coupled %,max skew mm,max skew ps")?;
            let [gap_mm, coupled_min_percent, skew_max_mm, skew_max_ps] = forms::vector(values)?;
            Some(PairLimits {
                net: net.trim().into(),
                gap_mm,
                coupled_min_percent,
                skew_max_mm,
                skew_max_ps,
            })
        };
        Some(Fast {
            ohms: forms::positive(target)?,
            tolerance_ohms: forms::number(tolerance)?,
            termination_ohms: maybe(termination)?,
            reflection_limit: forms::number(gamma)?,
            pair,
        })
    } else if !pair.is_empty() {
        return Err("Give the single-ended fast-link requirements for this pair".into());
    } else {
        None
    };
    let line = Line {
        driver,
        inputs,
        extra_pull_ohms,
        budget_ns: maybe(budget)?,
        fast,
    };
    line.validate()?;
    let propagation = maybe(flight)?;
    match model.as_str() {
        "ideal" | "bench" => {
            if propagation.is_some_and(|t| t < 0.) {
                return Err("Propagation time cannot be negative".into());
            }
        }
        path if path.starts_with("electronics/") && path.ends_with(".kicad_pcb") => {
            if reference.is_empty() || propagation.is_some() {
                return Err(
                    "Give the return net and leave flight time blank for a routed board".into(),
                );
            }
        }
        _ => return Err("Choose ideal, bench or a project board path".into()),
    }
    Ok((line, propagation))
}
fn prepare(s: &Session, k: Key, fields: Values) -> Result<Job, String> {
    let (line, propagation) = spec(&fields)?;
    let experiment = &fields[0];
    let timing = kept_of(s, experiment)?
        .timing
        .into_iter()
        .find(|t| t.link == fields[1])
        .ok_or("Use Set timing limit on this experiment and link first")?;
    let mut inputs = k.inputs(
        s,
        [
            format!("experiments/{experiment}.json"),
            schedule::path(experiment),
        ],
    )?;
    let model = fields[9].clone();
    let reference = fields[10].clone();
    let mut board = None;
    let mut extra = vec![];
    if model != "ideal" {
        for p in s.sources().keys().filter(|p| {
            p.ends_with(".kicad_sch")
                || p.ends_with(".kicad_pro")
                || model == "bench" && p.starts_with("bench/")
        }) {
            inputs.add(s, p)?
        }
        let sheet = circuit::sheet(s)?;
        let terminals = line
            .terminals()
            .map(|pin| sheet.terminal(pin).cloned())
            .collect::<Result<BTreeSet<_>, _>>()?;
        let driver = sheet.terminal(&line.driver.pin)?;
        let i = sheet
            .graph()
            .group_of(driver)
            .ok_or("The driver is open on the schematic")?;
        if !terminals.is_subset(&sheet.graph().groups[i]) {
            return Err("The receivers do not all share the driver's schematic net".into());
        }
        if model == "bench" {
            let observed = circuit::bind(s)?
                .realized
                .ok_or("Place the signal pins on a physical bench")?;
            let actual = observed
                .groups
                .iter()
                .find(|g| g.contains(driver))
                .ok_or("No driver contact")?;
            if !terminals.is_subset(actual) || !actual.is_subset(&sheet.graph().groups[i]) {
                return Err("The physical signal is open or shorted. Compare the wiring before predicting timing.".into());
            }
            extra.extend(actual.difference(&terminals).filter_map(|t| sheet.label(t)));
            extra.extend(observed.unknown);
        } else {
            inputs.add(s, &model)?;
            let f = BoardFile::parse(&model, s.bytes_of(&model).ok_or("Missing board")?)?;
            let mapped = sheet.pins_on(&f)?;
            let mut net = None;
            let mut pads = BTreeSet::new();
            for pin in &terminals {
                let pad = mapped.pad(pin).cloned().ok_or_else(|| {
                    format!(
                        "No matching board pad for {}",
                        sheet.label(pin).unwrap_or_default()
                    )
                })?;
                let routed = f
                    .placement(&pad.footprint)
                    .and_then(|p| p.nets.get(&pad.pad))
                    .ok_or("An endpoint pad has no net")?;
                if net
                    .replace(routed.clone())
                    .is_some_and(|name| name != *routed)
                {
                    return Err("Board endpoints name different nets".into());
                }
                pads.insert(pad);
            }
            let islands = f.islands()?;
            let actual = islands
                .iter()
                .find(|i| pads.is_subset(&i.pads))
                .ok_or("Route the signal to all receivers. The copper is open.")?;
            for pad in actual.pads.difference(&pads) {
                extra.push(format!(
                    "{}.{}",
                    f.placement(&pad.footprint)
                        .and_then(|p| p.reference())
                        .unwrap_or(&pad.footprint),
                    pad.pad
                ))
            }
            board = Some((f, net.ok_or("No board net")?));
        }
    }
    Ok(Box::new(move || {
        let mut basis = model;
        let routes = if let Some((file, signal)) = board {
            let physical = Finished::read(&file, [0, 0])?;
            basis = physical.summary();
            let pair = line
                .fast
                .as_ref()
                .and_then(|f| f.pair.as_ref())
                .map(|p| (p.net.as_str(), p.gap_mm));
            Some(lince_ecad::rules::link::inspect(
                &physical, &signal, &reference, pair,
            )?)
        } else {
            None
        };
        let mut report = link::compare(&line, &timing, propagation, routes.as_ref())?;
        report.lines.insert(0, basis);
        if !extra.is_empty() {
            report.unresolved.push(format!(
                "Uncharacterised load or unbound contact · {}",
                extra.join(", ")
            ))
        }
        k.produce(inputs, VERSION, report, vec![])
    }))
}

impl Study<13> for Inspector {
    type Config = Values;
    type Output = Report;
    const TITLE: &'static str = "Signal integrity";
    const KIND: &'static str = "signal";
    const BUDGET_MS: u64 = 8000;
    fn parse(&self, _: &Shared, fields: Values) -> Result<Values, String> {
        spec(&fields)?;
        Ok(fields)
    }
    fn fields(&self, c: &Values) -> Values {
        c.clone()
    }
    fn prepare(&self, s: &Session, k: Key, c: Values) -> Result<Job, String> {
        prepare(s, k, c)
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Values,
        f: &Field<Report>,
        query: &str,
    ) -> Result<String, String> {
        if f.producer != VERSION {
            return Err("Recompute link margins with the current solver".into());
        }
        Ok(f.data.text(query))
    }
}
pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    forms::panel(
        w,
        parent,
        v,
        Inspector,
        &[
            "Use Set timing limit for the main pull-up and line-only pF. Give driver VOL max, VOH min, sink mA and delay ns. The pull-ups share the high level. Leave output Ω blank for a released bus.",
            "Separate receivers with semicolons. For bench or ideal, give flight time in ns if known. For a board, enter electronics/name.kicad_pcb and the return net. The endpoints select the signal copper.",
            "Optional fast link uses target Ω, tolerance Ω, AC termination Ω or ?, maximum reflection magnitude. Pair uses mate=gap mm,minimum coupled %,maximum skew mm,maximum skew ps. Inspect by pin, layer or track.",
        ],
        [
            ("Timing experiment", "", 140.),
            ("Timed link", "", 115.),
            ("Driver terminal", "", 110.),
            ("Driver V,V,mA,ns", "", 168.),
            ("Receivers pin=VIL,VIH,pF", "", 230.),
            ("Extra pull-ups Ω", "", 115.),
            ("Output Ω", "", 72.),
            ("Data valid by ns", "", 100.),
            ("Flight time ns", "", 90.),
            ("Link model", "", 230.),
            ("Link reference net", "", 117.),
            ("Fast link limits", "", 159.),
            ("Pair limits", "", 213.),
        ],
        "",
    );
}

#[cfg(test)]
mod tests {
    use super::super::{remove_timing_in, set_timing_in};
    use super::*;
    use lince_ailuros_project::session::Seed;
    #[test]
    fn measured_thresholds_and_rise_against_detailed_circuit() {
        let (mut s, _) = Session::new_project("Signal", Seed::Experiment).unwrap();
        let k = Key::new("signal", "edges").unwrap();
        let mut fields = [
            "Signal",
            "SDA",
            "U1.1",
            "0,3.3,6,1",
            "U2.1=0.99,2.31,0",
            "",
            "",
            "300",
            "0.4",
            "ideal",
            "",
            "",
            "",
        ]
        .map(str::to_string);
        let save = |s: &mut Session, fields: &Values| {
            let preview = s.preview(&k.edit(fields).unwrap()).unwrap();
            s.apply(preview).unwrap();
        };
        save(&mut s, &fields);
        let run = |s: &mut Session| {
            let job = prepare(s, k.clone(), k.read(s).unwrap()).unwrap();
            job().unwrap().stage(s).unwrap();
            k.result::<Report>(s).unwrap().data
        };
        for (pf, expected) in [(100., 84.729786), (200., 169.459572)] {
            set_timing_in(
                &mut s,
                "Signal",
                TimingLimit {
                    link: "SDA".into(),
                    pull_up_ohms: 1000.,
                    load_farads: pf * 1e-12,
                    max_rise_s: Some(120e-9),
                },
            )
            .unwrap();
            let report = run(&mut s);
            assert!((report.rise_ns - expected).abs() < 1e-5);
            assert!((report.comparison_ns.unwrap() - expected).abs() < 1.);
            assert_eq!(report.failures.is_empty(), pf == 100.);
        }
        remove_timing_in(&mut s, "Signal", "SDA").unwrap();
        assert!(k.result::<Report>(&s).is_err());
        let result = run(&mut s);
        assert!(result.margin_ns.is_none());
        assert!(result.text("").contains("Rise margin unknown"));
        fields[4] = "U2.1=0.99,2.31,20; U3.2=1,3.4,30".into();
        fields[5] = "1000".into();
        save(&mut s, &fields);
        let result = run(&mut s);
        assert!((result.rise_ns - 105.91223).abs() < 1e-4);
        assert!(result.failures.iter().any(|v| v.contains("U3.2")));
        assert!(result.text("").contains("waveform"));
    }
}
