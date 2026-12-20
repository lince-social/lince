//! Ideal switch-level checks. Bodies have already been checked against
//! the rails. Floating nodes may retain their previous value between
//! phases of a latch. A checked output must have a conducting driver.
use super::*;
use crate::silicon::{
    geometry::check::Islands,
    models::{Behavior, Channel, Circuit},
};

struct Switches {
    rails: [usize; 2],
    inputs: Vec<usize>,
    output: usize,
    devices: Vec<(usize, usize, usize, bool)>,
    state: Vec<Option<bool>>,
}
impl Switches {
    fn new(c: &Circuit, t: &Technology) -> Result<Self, String> {
        let mut ids = BTreeMap::new();
        for name in c.terminals(&t.kit).into_values() {
            let n = ids.len();
            ids.entry(name).or_insert(n);
        }
        let mut devices = vec![];
        for m in c.transistors.values() {
            let model = t.models.devices.get(&m.model).ok_or("Missing MOS model.")?;
            devices.push((
                ids[&m.gate],
                ids[&m.source],
                ids[&m.drain],
                model.channel == Channel::N,
            ));
        }
        let k = &t.kit.routing;
        Ok(Self {
            rails: [ids[&k.ground], ids[&k.power]],
            inputs: c.inputs.iter().map(|x| ids[x]).collect(),
            output: ids[&c.output],
            devices,
            state: vec![None; ids.len()],
        })
    }
    fn phase(
        &mut self,
        data: bool,
        clock_or_b: bool,
        expected: Option<bool>,
    ) -> Result<(), String> {
        let n = self.state.len();
        let drive = self
            .rails
            .into_iter()
            .zip([false, true])
            .chain(self.inputs.iter().copied().zip([data, clock_or_b]))
            .collect::<Vec<_>>();
        for &(i, x) in &drive {
            self.state[i] = Some(x)
        }
        // A static phase begins after the complementary controls driven
        // directly by an input have settled. No overlap timing claim is
        // made by this ideal-switch comparison.
        for &(gate, source, drain, is_n) in &self.devices {
            if is_n
                && source == self.rails[0]
                && self.inputs.contains(&gate)
                && self.devices.contains(&(gate, self.rails[1], drain, false))
            {
                self.state[drain] = self.state[gate].map(|v| !v);
            }
        }
        for _ in 0..2 * n + 8 {
            let mut links = Islands::new(n);
            for &(gate, s, d, on) in &self.devices {
                if self.state[gate] == Some(on) {
                    links.join(s, d)
                }
            }
            let mut driven = vec![0u8; n];
            let mut stored = vec![0u8; n];
            for &(i, x) in &drive {
                driven[links.root(i)] |= 1 << u8::from(x)
            }
            for (i, v) in self.state.iter().enumerate() {
                if let Some(x) = v {
                    stored[links.root(i)] |= 1 << u8::from(*x)
                }
            }
            let mut next = (0..n)
                .map(|i| {
                    let g = links.root(i);
                    match if driven[g] == 0 { stored[g] } else { driven[g] } {
                        1 => Some(false),
                        2 => Some(true),
                        _ => None,
                    }
                })
                .collect::<Vec<_>>();
            // Keep ideal sources fixed even during a transition. Any
            // contention still present at equilibrium is a hard failure.
            for &(i, x) in &drive {
                next[i] = Some(x)
            }
            if next == self.state {
                if driven.contains(&3) {
                    return Err("A settled switch path shorts independent sources.".into());
                }
                if let Some(want) = expected {
                    let got = next[self.output];
                    if got != Some(want) || driven[links.root(self.output)] == 0 {
                        return Err(format!(
                            "Inputs {data}, {clock_or_b} · expected driven {want}, got {got:?}."
                        ));
                    }
                }
                return Ok(());
            }
            self.state = next;
        }
        Err("Switch network did not settle.".into())
    }
}
pub fn compare(c: &Circuit, t: &Technology) -> Result<usize, String> {
    if c.behavior == Behavior::Dff {
        // Both data values at each of two consecutive rising edges.
        // Settle a full low phase, then perturb D while CK remains high.
        let mut checked = 0;
        for a in [false, true] {
            for b in [false, true] {
                let mut s = Switches::new(c, t)?;
                s.phase(a, false, None)?;
                s.phase(a, true, Some(a))?;
                s.phase(!a, true, Some(a))?;
                s.phase(!a, false, Some(a))?;
                s.phase(b, false, Some(a))?;
                s.phase(b, true, Some(b))?;
                s.phase(!b, true, Some(b))?;
                checked += 6;
            }
        }
        return Ok(checked);
    }
    let mut checked = 0;
    for i in 0..(1usize << c.inputs.len()) {
        let a = i & 1 != 0;
        let b = i & 2 != 0;
        let output = match c.behavior {
            Behavior::And => a && b,
            Behavior::Or => a || b,
            Behavior::Xor => a ^ b,
            Behavior::Inverter => !a,
            Behavior::Buffer => a,
            Behavior::Dff => return Err("Clock required.".into()),
        };
        Switches::new(c, t)?.phase(a, b, Some(output))?;
        checked += 1;
    }
    Ok(checked)
}
