//! DC stamp for an unloaded eight-pin device with ideal, ground-referenced
//! drives and two voltage-controlled voltage sources. Pin indices start at 0.
use crate::{Error, Plan};

#[derive(Clone, Copy)]
pub struct Source {
    pub output: usize,
    pub positive: usize,
    pub negative: usize,
    pub gain: f64,
}

pub fn unloaded_dc(drive: [Option<f64>; 8], sources: [Source; 2]) -> Result<[f64; 8], Error> {
    // Unknowns are the eight node potentials followed by each source's branch current.
    let plan = Plan::new(vec![Default::default(); 16]);
    let mut system = plan.system();
    let mut assigned = [false; 8];
    for (node, drive) in drive.into_iter().enumerate() {
        let v = Some(node);
        let branch = Some(8 + node);
        system.add(v, branch, 1.);
        system.add(branch, v, 1.);
        if let Some(volts) = drive {
            if !volts.is_finite() {
                return Err(Error::InvalidModel);
            }
            assigned[node] = true;
            system.rhs(branch, volts);
        }
    }
    for Source {
        output,
        positive,
        negative,
        gain,
    } in sources
    {
        if output >= 8 || positive >= 8 || negative >= 8 || assigned[output] || !gain.is_finite() {
            return Err(Error::InvalidModel);
        }
        assigned[output] = true;
        let branch = Some(8 + output);
        system.add(branch, Some(positive), -gain);
        system.add(branch, Some(negative), gain);
    }
    if assigned.contains(&false) {
        return Err(Error::InvalidModel);
    }
    let x = system.solve()?;
    Ok(std::array::from_fn(|i| x[i]))
}
