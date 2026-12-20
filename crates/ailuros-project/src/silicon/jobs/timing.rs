//! Consume the full path records, including failing margins. The absence
//! of a required endpoint in either direction is never evidence of slack.
use super::*;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Path {
    pub start: String,
    pub end: String,
    pub slack_ns: f64,
    pub line: usize,
    pub met: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub setup: Vec<Path>,
    pub hold: Vec<Path>,
}
/// Track legal launch points through each combinational cone. A register
/// ends one path and starts another, regardless of how buffers split nets.
fn launches(plan: &Plan) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut nets = BTreeMap::new();
    for bus in ["pixel", "bias"] {
        for i in 0..8 {
            let name = format!("{bus}[{i}]");
            nets.insert(name.clone(), BTreeSet::from([name]));
        }
    }
    let mut paths = BTreeMap::new();
    for gate in &plan.gates {
        let sources = |i: usize| {
            nets.get(&gate.from[i])
                .ok_or_else(|| format!("Unknown data source {} for {}.", gate.from[i], gate.name))
        };
        let mut start = sources(0)?.clone();
        if gate.function == gates::Function::Dff {
            if gate.from[1] != "clk" || paths.insert(gate.name.clone(), start).is_some() {
                return Err(format!("Invalid capture register {}.", gate.name));
            }
            start = BTreeSet::from([gate.name.clone()]);
        } else {
            start.extend(sources(1)?.iter().cloned());
        }
        if gate.to.starts_with("result[") {
            paths.insert(gate.to.clone(), start.clone());
        }
        if nets.insert(gate.to.clone(), start).is_some() {
            return Err(format!("Multiple drivers on {}.", gate.to));
        }
    }
    Ok(paths)
}
impl Margins {
    pub fn read(data: &str, corner: &str, plan: &Plan) -> Result<Self, String> {
        if data.len() > 16 * 1024 * 1024 || data.to_ascii_lowercase().contains("unconstrained") {
            return Err("An unconstrained path or oversize report blocks timing.".into());
        }
        let mut lines = data
            .lines()
            .enumerate()
            .filter(|(_, s)| !s.trim().is_empty())
            .map(|(i, s)| (i + 1, s.trim()));
        if lines.next().map(|x| x.1) != Some(format!("corner {corner}").as_str()) {
            return Err("Wrong timing corner.".into());
        }
        if lines.next().map(|x| x.1) != Some("setup paths") {
            return Err("Resolve clock coverage, IO delays, combinational loops or other check_setup findings.".into());
        }
        let required = plan
            .gates
            .iter()
            .filter(|g| g.function == gates::Function::Dff)
            .map(|g| g.name.clone())
            .chain((0..8).map(|i| format!("result[{i}]")))
            .collect::<BTreeSet<_>>();
        if required.len() != 32 {
            return Err("Expect 24 capture registers and eight data outputs.".into());
        }
        let legal = launches(plan)?;
        let (mut setup, mut hold) = (vec![], vec![]);
        let (mut start, mut end) = (None, None);
        let (mut min, mut path_type) = (false, false);
        for (line, s) in lines {
            let bad = || format!("Incomplete or ambiguous path at timing line {line}.");
            if s == "hold paths" {
                if start.is_some() || end.is_some() || min {
                    return Err(bad());
                }
                min = true;
            } else if let Some(rest) = s.strip_prefix("Startpoint:") {
                if start.is_some() || end.is_some() {
                    return Err(bad());
                }
                start = Some(rest.split_whitespace().next().ok_or_else(bad)?.to_owned());
            } else if let Some(rest) = s.strip_prefix("Endpoint:") {
                if start.is_none() || end.is_some() {
                    return Err(bad());
                }
                end = Some(rest.split_whitespace().next().ok_or_else(bad)?.to_owned());
            } else if let Some(rest) = s.strip_prefix("Path Type:") {
                if end.is_none() || path_type || rest.trim() != if min { "min" } else { "max" } {
                    return Err(bad());
                }
                path_type = true
            } else if s.split_whitespace().any(|w| w == "slack") {
                let mut pieces = s.split_whitespace();
                let slack_ns = pieces
                    .next()
                    .ok_or_else(bad)?
                    .parse::<f64>()
                    .map_err(|_| bad())?;
                if !path_type || !slack_ns.is_finite() || pieces.next() != Some("slack") {
                    return Err(bad());
                }
                let met = match pieces.next() {
                    Some("(MET)") if slack_ns >= 0. => true,
                    Some("(VIOLATED)") if slack_ns <= 0. => false,
                    _ => return Err(bad()),
                };
                let record = Path {
                    start: start.take().ok_or_else(bad)?,
                    end: end.take().ok_or_else(bad)?,
                    slack_ns,
                    met,
                    line,
                };
                if legal
                    .get(&record.end)
                    .is_none_or(|starts| !starts.contains(&record.start))
                {
                    return Err(format!(
                        "Timing line {line} links unrelated endpoints {} and {}.",
                        record.start, record.end
                    ));
                }
                if min {
                    hold.push(record)
                } else {
                    setup.push(record)
                }
                path_type = false;
            }
        }
        if start.is_some() || end.is_some() {
            return Err("Truncated timing path.".into());
        }
        for (kind, paths) in [("setup", &mut setup), ("hold", &mut hold)] {
            paths.sort_by(|a, b| {
                a.met
                    .cmp(&b.met)
                    .then_with(|| a.slack_ns.total_cmp(&b.slack_ns))
            });
            let got = paths.iter().map(|p| p.end.clone()).collect::<BTreeSet<_>>();
            if got != required || paths.len() != required.len() {
                return Err(format!(
                    "Check {kind} endpoints. Missing {:?}, extra {:?}, {} paths.",
                    required.difference(&got),
                    got.difference(&required),
                    paths.len()
                ));
            }
        }
        Ok(Self { setup, hold })
    }
    pub fn passed(&self) -> bool {
        !self.setup.is_empty()
            && !self.hold.is_empty()
            && self
                .setup
                .iter()
                .chain(&self.hold)
                .all(|p| p.met && p.slack_ns >= 0.)
    }
    pub fn describe(&self) -> String {
        [("setup", &self.setup), ("hold", &self.hold)]
            .into_iter()
            .filter_map(|(kind, list)| {
                let p = list.first()?;
                Some(format!(
                    "{kind} · {} → {} · {:.6} ns · {} · line {} · {} endpoints",
                    p.start,
                    p.end,
                    p.slack_ns,
                    if p.met { "met" } else { "violated" },
                    p.line,
                    list.len()
                ))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
