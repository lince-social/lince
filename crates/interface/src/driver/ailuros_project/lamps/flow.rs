//! Read the active electrical model once. The light is a Boolean signal.
//! It introduces no additional electrical demand. No optical efficiency
//! has been supplied, so the diode's electrical loss stays explicit.
use super::*;

pub(super) struct Flow {
    pub supplied_w: Option<f64>,
    pub heat: Option<[f64; 3]>,
    pub storage_w: Option<f64>,
    pub cycle_j: Option<f64>,
    pub light: bool,
    pub edges: u64,
}
impl Lamps {
    fn flow(&self, i: usize) -> Result<Flow, String> {
        let l = self.lamps.get(i).ok_or("No such lamp")?;
        let name = Self::object(i);
        let connected = self.accounting.electrical_loads().contains(&name);
        let cycle_j = self.accounting.counted().get(&name).map(|v| v.value);
        let mut flow = Flow {
            light: l.on,
            edges: l.edges,
            supplied_w: None,
            heat: None,
            storage_w: None,
            cycle_j,
        };
        match &l.behavior {
            Behavior::Detailed { group, .. } => {
                if cycle_j.is_some() || !connected {
                    return Err("Conflicting circuit and interval owners".into());
                }
                let w = |id| {
                    group
                        .watts(id)
                        .map_err(|e| format!("No solved power for element {id} · {e:?}"))
                };
                let supplied = -w(BATTERY)?;
                let heat = [w(R1)?, w(R2)?, w(LED)?];
                let storage = w(C1)?;
                // The ideal trigger mirrors its drive current on the input
                // rail. Its controlled source and driver are internal paths.
                let residual = supplied - heat.iter().sum::<f64>() - storage;
                if !residual.is_finite() || residual.abs() > 1e-7 * (1. + supplied.abs()) {
                    return Err(format!(
                        "Review the electrical power balance · {residual:.9} W unaccounted for"
                    ));
                }
                flow.supplied_w = Some(supplied);
                flow.storage_w = Some(storage);
                flow.heat = Some(heat);
            }
            Behavior::Timed { .. } if l.equivalent => {
                if cycle_j.is_some() || !connected {
                    return Err("Conflicting terminal and interval owners".into());
                }
                let amps = self.equivalent_amps(i, l.on);
                if !(amps.is_finite() && amps >= 0.) {
                    return Err("Invalid equivalent terminal current".into());
                }
                flow.supplied_w = Some(RAIL * amps);
            }
            Behavior::Timed { .. } if !connected => (),
            Behavior::Unpowered if !connected && cycle_j.is_none() => flow.supplied_w = Some(0.),
            Behavior::Stopped if !connected && cycle_j.is_none() => (),
            _ => return Err("A withdrawn circuit still owns a load".into()),
        }
        Ok(flow)
    }

    pub(crate) fn balance(&self, index: usize) -> String {
        let flow = match self.flow(index) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let signal = if flow.light { "on" } else { "off" };
        let supply = match (flow.supplied_w, flow.cycle_j) {
            (Some(w), None) => format!("VCC to RET · {w:.9} W from the supply"),
            (None, Some(j)) => format!("No terminal load · {j:.9} J per complete cycle estimated"),
            _ => "Supply unavailable".to_owned(),
        };
        let heat = match (flow.heat, flow.storage_w) {
            (Some([r1, r2, led]), Some(stored)) => format!(
                "Loss {:.9} W · R1 {r1:.9} W · R2 {r2:.9} W · LED {led:.9} W · C1 storage rate {stored:+.9} W · no optical efficiency assumed",
                r1 + r2 + led
            ),
            _ => "Internal losses and storage unavailable".to_owned(),
        };
        format!(
            "Copy {} · {supply}\n{heat}\nLight signal {signal} · {} change(s) · one emitter",
            index + 1,
            flow.edges
        )
    }

    /// Explicitly start a fresh detailed circuit when a study forbids a
    /// timed restart. Prepare its complete state before restoring power.
    pub(crate) fn start_detailed(&mut self, index: usize, at: u64) -> Result<(), String> {
        self.refuse_without_solver()?;
        let lamp = self.lamps.get(index).ok_or("Select a copy first")?;
        if !matches!(&lamp.behavior, Behavior::Stopped | Behavior::Unpowered) {
            return Err("Use Run in detail for a running lamp".into());
        }
        super::budget::admit(self.len(), self.solvers() + 1, super::budget::allowance())?;
        let (group, trigger) = self
            .circuit_of(index)
            .group(LOWER, true, 13 + index as u64)?;
        self.advance(at)?;
        let lamp = &mut self.lamps[index];
        if !lamp.on {
            lamp.edges = lamp.edges.saturating_add(1);
            if lamp.trace.len() >= TRACE {
                lamp.trace.remove(0);
            }
            lamp.trace.push(at);
        }
        lamp.on = true;
        lamp.replay = None;
        lamp.frozen = None;
        lamp.behavior = Behavior::Detailed {
            group: Box::new(group),
            trigger: Box::new(trigger),
            origin_ns: at,
        };
        self.accounting.release(&Self::object(index), true);
        self.mark(index, at, Model::Detailed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_light_signal_and_one_power_owner_across_model_changes() {
        let mut room = Lamps::new(Circuit::BLINK);
        let copy = room.add(0).unwrap();
        room.advance(200_000_000).unwrap();
        let active = room.flow(copy).unwrap();
        let supplied = active.supplied_w.unwrap();
        assert!((supplied - 0.05).abs() < 0.001);
        assert!(active.heat.is_some() && active.storage_w.is_some());
        assert!(active.cycle_j.is_none());
        room.set_equivalent(copy, true).unwrap();
        room.time(copy, 200_000_000).unwrap();
        let terminal = room.flow(copy).unwrap();
        assert_eq!(active.edges, terminal.edges);
        assert!(terminal.heat.is_none() && terminal.cycle_j.is_none());
        let w = 5. * (0.01 + 10e-6 * (5. / 3.) / 0.5);
        assert!((terminal.supplied_w.unwrap() - w).abs() < 1e-9);
        assert_eq!(room.solvers(), 0);
        assert!(room.recheck(copy).is_err());
        room.set_equivalent(copy, false).unwrap();
        let signal = room.flow(copy).unwrap();
        assert_eq!((signal.light, signal.edges), (active.light, active.edges));
        assert!((signal.cycle_j.unwrap() - w * 0.5).abs() < 1e-9);
        assert!(signal.supplied_w.is_none());
        room.stop(copy, 200_000_000).unwrap();
        room.start_detailed(copy, 200_000_000).unwrap();
        assert_eq!((room.live_timers(), room.solvers()), (0, 1));
        assert!(room.flow(copy).unwrap().cycle_j.is_none());
    }
}
